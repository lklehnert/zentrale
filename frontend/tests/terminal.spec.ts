import {
  chatActions,
  openVMTerminal,
  openWorkspace,
} from "./fixtures/chat-actions";
import { expect, test, type WebSocketRoute } from "@playwright/test";
import { bootstrapData, isTranscriptQuery } from "./fixtures/bootstrap-data";
import { Buffer } from "node:buffer";
import { installPushFixture } from "./fixtures/push-fixture";
import { loadTerminalCore } from "../src/terminal-core";

import {
  agent,
  agents,
  config,
  project,
  transcript,
} from "./fixtures/visual-data";

function terminalInput(socket: WebSocketRoute, data: string | Buffer) {
  if (typeof data !== "string") return data;
  const message = JSON.parse(data);
  if (Number.isInteger(message.sequence))
    socket.send(JSON.stringify({ type: "ack", sequence: message.sequence }));
  if (message.type === "input")
    return Buffer.from(
      message.data,
      message.encoding === "base64" ? "base64" : "utf8",
    );
  return undefined;
}

test("resized scrollback reads blank cells outside the stored line", async () => {
  const core = await loadTerminalCore();
  core.init(80, 5);
  core.writeString("before\r\n\r\n".repeat(12));
  core.resize(96, 5);

  const rows = Array.from({ length: core.getScrollbackCount() }, (_, n) => n);
  const blank = rows.find((row) => core.getScrollbackLineLen(row) === 0);
  const short = rows.find((row) => core.getScrollbackLineLen(row) === 6);
  expect(blank).toBeDefined();
  expect(short).toBeDefined();
  expect(core.getScrollbackCell(short!, 0).char).toBe("b".codePointAt(0));
  for (const row of [blank!, short!]) {
    expect(core.getScrollbackCell(row, 95)).toEqual({
      char: 32,
      fg: 256,
      bg: 256,
      flags: 0,
      width: 1,
    });
  }
  expect(core.getScrollbackCell(blank!, 0).char).toBe(32);
});

test("wterm stays responsive while hidden conversation pushes are suspended and resumes on close", async ({
  page,
}, testInfo) => {
  test.setTimeout(60000);
  const diagnostics: string[] = [];
  page.on("console", (message) => {
    if (message.text().startsWith("TERMINAL_TRACE ")) {
      diagnostics.push(message.text());
      if (diagnostics.length > 200) diagnostics.shift();
    }
  });
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  await page.addInitScript(() => {
    const stats = { sent: 0, received: 0, lastReceived: "" };
    Object.assign(window, { terminalTransportStats: stats });
    const trace = (kind: string) =>
      console.debug(
        "TERMINAL_TRACE " +
          JSON.stringify({
            kind,
            at: performance.now(),
            ...stats,
            active: document.activeElement?.tagName,
          }),
      );
    window.addEventListener(
      "keydown",
      (event) => {
        if (event.key === "x") trace("keydown");
      },
      true,
    );
    const NativeSocket = window.WebSocket;
    window.WebSocket = class extends NativeSocket {
      constructor(url: string | URL, protocols?: string | string[]) {
        super(url, protocols);
        if (String(url).includes("/terminal/"))
          this.addEventListener("message", (event) => {
            stats.received++;
            stats.lastReceived =
              event.data instanceof ArrayBuffer
                ? new TextDecoder().decode(event.data).slice(-200)
                : String(event.data).slice(-200);
            trace("received");
          });
      }
      send(data: Parameters<WebSocket["send"]>[0]) {
        if (this.url.includes("/terminal/")) {
          stats.sent++;
          trace("sent");
        }
        super.send(data);
      }
    };
  });
  const messages = Array.from({ length: 1000 }, (_, index) => ({
    ...transcript.messages[0],
    id: `terminal-perf-${index}`,
    role: "assistant",
    content:
      `Historical message ${index} ` + "Background conversation. ".repeat(20),
    wire:
      index >= 900
        ? JSON.stringify({
            tool_calls: [
              {
                id: `call-${index}`,
                type: "function",
                function: {
                  name: "exec",
                  arguments: JSON.stringify({
                    cmd: "printf '" + "x".repeat(20000) + "'",
                    timeout_ms: 30000,
                  }),
                },
              },
            ],
          })
        : "",
    callId: "",
    toolName: "",
    change: null,
    changes: [],
    activities: [],
  }));
  const resolve = (query: string) => {
    const data = query.includes("status{")
      ? { status: { needsSetup: false, authenticated: true } }
      : isTranscriptQuery(query)
        ? {
            ...transcript,
            agent,
            messages,
            recentMessages: [],
            questions: [],
            jobs: [],
          }
        : query.includes("agents:conversations(workspaceId:")
          ? { project, agents }
          : config;
    return bootstrapData(query, data);
  };
  const push = await installPushFixture(page, resolve);
  let bootstrapReads = 0;
  await page.route("**/graphql", (route) => {
    const query = route.request().postDataJSON().query;
    if (query.includes("conversationBootstrap")) bootstrapReads++;
    return route.fulfill({
      json: { data: resolve(route.request().postDataJSON().query) },
    });
  });
  let echoes = 0;
  await page.routeWebSocket("**/terminal/**", (socket) => {
    socket.onMessage((data) => {
      const input = terminalInput(socket, data);
      if (input?.toString() === "x") {
        socket.send(Buffer.from(`\r\nECHO_${++echoes}\r\n`));
      }
    });
    socket.send(JSON.stringify({ type: "status", status: "ready" }));
    socket.send(
      Buffer.from(
        Array.from({ length: 2100 }, (_, n) => `Scrollback line ${n}\r\n`).join(
          "",
        ) + "SCROLLBACK_READY\r\n",
      ),
    );
  });
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  await openVMTerminal(page);
  const dialog = page.getByRole("dialog", { name: "VM-Terminal", exact: true });
  const screen = dialog.getByRole("group", {
    name: "Terminal-Ein- und Ausgabe",
    exact: true,
  });
  await expect(screen).toContainText("SCROLLBACK_READY");
  const bootstrapSubscription = push.frames
    .filter(
      (frame) =>
        frame.type === "subscribe" &&
        frame.query.includes("conversationBootstrap"),
    )
    .at(-1)!;
  const initialSubscriptions = push.frames.filter(
    (frame) =>
      frame.type === "subscribe" &&
      frame.requestId === bootstrapSubscription.requestId,
  ).length;
  await expect
    .poll(() =>
      push.frames.some(
        (frame) =>
          frame.type === "unsubscribe" &&
          frame.requestId === bootstrapSubscription.requestId,
      ),
    )
    .toBe(true);
  const initialReads = bootstrapReads;
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 4 });
  let revision = 0;
  const updates = setInterval(() => {
    messages[messages.length - 1].content =
      `Live background revision ${++revision}`;
    void push.push();
  }, 200);
  const latencies: number[] = [];
  try {
    await screen.locator("textarea").focus();
    // Sustain traffic beyond the reported five-second period. A short eager
    // burst can finish before periodic lifecycle/live-update work begins.
    for (let n = 1; n <= 80; n++) {
      const started = Date.now();
      await page.keyboard.type("x");
      await expect(screen).toContainText(`ECHO_${n}`, { timeout: 1000 });
      latencies.push(Date.now() - started);
      await page.waitForTimeout(125); // Deliberate typing cadence, not a retry.
    }
    expect(revision).toBeGreaterThan(0);
    expect(echoes).toBe(80);
    expect(
      Math.max(...latencies),
      "No multi-second terminal stalls at 4x CPU slowdown",
    ).toBeLessThan(1000);
    clearInterval(updates);
    messages[messages.length - 1].wire = "";
    messages[messages.length - 1].content =
      "LATEST_CONVERSATION_AFTER_TERMINAL";
    await push.push();
    await dialog
      .getByRole("button", { name: "Schließen", exact: true })
      .click();
    await expect(dialog).not.toBeVisible();
    await expect(
      page.getByText("LATEST_CONVERSATION_AFTER_TERMINAL", { exact: true }),
    ).toBeVisible();
    expect(
      bootstrapReads,
      "Closing uses the pushed snapshot, not another HTTP read",
    ).toBe(initialReads);
    expect(
      push.frames.filter(
        (frame) =>
          frame.type === "subscribe" &&
          frame.requestId === bootstrapSubscription.requestId,
      ),
    ).toHaveLength(initialSubscriptions + 1);
  } catch (error) {
    // Never issue another browser RPC on the failing/closing page: it can
    // consume the remaining test deadline and obscure the original failure.
    throw new Error(
      `Terminal latency diagnostics: ${JSON.stringify({ echoes, latencies, revision, diagnostics: diagnostics.slice(-6) })}\n${String(error)}`,
    );
  } finally {
    clearInterval(updates);
    await testInfo.attach("terminal-keystroke-to-paint.json", {
      body: JSON.stringify({
        latencies,
        backgroundUpdates: revision,
        echoes,
        diagnostics,
      }),
      contentType: "application/json",
    });
    // A closed target must not replace the useful latency assertion.
    await Promise.race([
      cdp
        .send("Emulation.setCPUThrottlingRate", { rate: 1 })
        .then(() => cdp.detach())
        .catch(() => {}),
      new Promise((resolve) => setTimeout(resolve, 500)),
    ]);
  }
});

test("real rejected WebSocket handshake shows actionable origin diagnostics", async ({
  page,
}) => {
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  await page.routeWebSocket("**/events?*", () => {});
  // Do not mock the terminal WebSocket: the real backend rejects the fixture's
  // nonexistent login. A failed upgrade must reach onerror and then the probe.
  let probes = 0;
  await page.route("**/terminal/**", (route) => {
    if (route.request().method() !== "POST") return route.fallback();
    probes++;
    expect(route.request().headers()["origin"]).toBe(
      new URL(page.url()).origin,
    );
    return route.fulfill({ status: 403, json: { message: "Forbidden" } });
  });
  await page.route("**/graphql", (route) => {
    const { query } = route.request().postDataJSON();
    const data = query.includes("status{")
      ? { status: { needsSetup: false, authenticated: true } }
      : isTranscriptQuery(query)
        ? {
            ...transcript,
            agent,
            messages: [],
            questions: [],
            jobs: [],
            recentMessages: [],
          }
        : query.includes("agents:conversations(workspaceId:")
          ? { project, agents }
          : config;
    return route.fulfill({ json: { data: bootstrapData(query, data) } });
  });
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  await openVMTerminal(page);
  const dialog = page.getByRole("dialog", { name: "VM-Terminal", exact: true });
  await expect(dialog.getByRole("alert")).toContainText(
    "Terminal-Origin abgelehnt",
  );
  await expect(
    dialog.getByRole("button", { name: "Erneut verbinden", exact: true }),
  ).toBeVisible();
  expect(probes).toBe(1);
});

test("opened startup transports reconnect to the same session, and missing exit receipts are errors", async ({
  page,
}) => {
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  await page.routeWebSocket("**/events?*", () => {});
  let probes = 0;
  await page.route("**/terminal/**", (route) => {
    if (route.request().method() !== "POST") return route.fallback();
    probes++;
    return route.fulfill({ status: 403, json: { message: "Forbidden" } });
  });
  const sockets: WebSocketRoute[] = [];
  let pings = 0;
  await page.routeWebSocket("**/terminal/**", (socket) => {
    sockets.push(socket);
    socket.onMessage((data) => {
      if (typeof data === "string" && JSON.parse(data).type === "ping") {
        pings++;
        socket.send(JSON.stringify({ type: "pong" }));
      }
    });
    socket.send(
      JSON.stringify({
        type: "status",
        status: sockets.length === 1 ? "starting" : "ready",
      }),
    );
  });
  await page.route("**/graphql", (route) => {
    const { query } = route.request().postDataJSON();
    const data = query.includes("status{")
      ? { status: { needsSetup: false, authenticated: true } }
      : isTranscriptQuery(query)
        ? {
            ...transcript,
            agent,
            messages: [],
            questions: [],
            jobs: [],
            recentMessages: [],
          }
        : query.includes("agents:conversations(workspaceId:")
          ? { project, agents }
          : config;
    return route.fulfill({ json: { data: bootstrapData(query, data) } });
  });
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  // Install after navigation: routeWebSocket installs its own constructor in
  // an init script, whose ordering against other init scripts is unspecified.
  await page.evaluate(() => {
    const RoutedSocket = window.WebSocket;
    window.WebSocket = class extends RoutedSocket {
      constructor(url: string | URL, protocols?: string | string[]) {
        super(url, protocols);
        if (String(url).includes("/terminal/")) {
          Object.assign(window, { testTerminalSocket: this });
        }
      }
    };
  });
  await openVMTerminal(page);
  const dialog = page.getByRole("dialog", { name: "VM-Terminal", exact: true });
  await expect(dialog.getByRole("status")).toHaveText(
    "Terminal-Verbindung wird vorbereitet …",
  );
  await expect.poll(() => pings).toBe(1); // onopen ran, even though PTY is not ready.
  await page.evaluate(() => {
    const socket = (window as typeof window & { testTerminalSocket: WebSocket })
      .testTerminalSocket;
    socket.dispatchEvent(new Event("error"));
  });
  await expect.poll(() => sockets.length).toBe(2);
  await expect(dialog.getByRole("status")).toHaveText("Verbunden");
  expect(new URL(sockets[1].url()).searchParams.get("session")).toBe(
    new URL(sockets[0].url()).searchParams.get("session"),
  );
  expect(probes).toBe(0);
  sockets[1].send(JSON.stringify({ type: "exit" }));
  await expect(dialog.getByRole("alert")).toHaveText(
    "Terminal-Verbindung wurde unerwartet unterbrochen.",
  );
  expect(sockets).toHaveLength(2);
  expect(probes).toBe(0);
});

test("macOS Neo2 Option keys and dead keys reach the VM as text", async ({
  page,
}) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "platform", { value: "MacIntel" });
    localStorage.setItem("zentrale-locale", "de");
  });
  const resolve = (query: string) =>
    query.includes("status{")
      ? { status: { needsSetup: false, authenticated: true } }
      : isTranscriptQuery(query)
        ? bootstrapData(query, { ...transcript, agent })
        : config;
  await installPushFixture(page, resolve);
  await page.route("**/graphql", (route) =>
    route.fulfill({
      json: { data: resolve(route.request().postDataJSON().query) },
    }),
  );
  const input: Buffer[] = [];
  const sockets: WebSocketRoute[] = [];
  await page.routeWebSocket("**/terminal/**", (socket) => {
    sockets.push(socket);
    socket.onMessage((data) => {
      const bytes = terminalInput(socket, data);
      if (bytes) input.push(bytes);
    });
    socket.send(JSON.stringify({ type: "status", status: "ready" }));
  });

  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  await openVMTerminal(page);
  const dialog = page.getByRole("dialog", { name: "VM-Terminal" });
  const field = dialog.getByRole("textbox", { name: "Terminal-Eingabe" });
  await expect(field).toBeFocused();

  // Playwright supplies the layout-resolved key and the browser text commit
  // separately, since the CI host has no macOS keyboard layout or Karabiner.
  const optionKeyDown = async (key: string, code: string, shiftKey = false) => {
    expect(
      await field.evaluate(
        (element, init) =>
          element.dispatchEvent(new KeyboardEvent("keydown", init)),
        { key, code, shiftKey, altKey: true, bubbles: true, cancelable: true },
      ),
    ).toBe(true);
  };

  await optionKeyDown("[", "KeyE");
  await page.keyboard.insertText("[");
  await optionKeyDown("ω", "KeyT", true);
  await page.keyboard.insertText("ω");
  await optionKeyDown("PageDown", "PageDown", true);
  await optionKeyDown("Dead", "PageDown", true);
  await field.evaluate((element: HTMLTextAreaElement) => {
    element.dispatchEvent(
      new CompositionEvent("compositionstart", { bubbles: true }),
    );
    element.value = "∞";
    element.dispatchEvent(
      new InputEvent("input", {
        data: "∞",
        inputType: "insertCompositionText",
        bubbles: true,
      }),
    );
    element.dispatchEvent(
      new CompositionEvent("compositionend", { data: "∞", bubbles: true }),
    );
    element.value = "∞";
    element.dispatchEvent(
      new InputEvent("input", {
        data: "∞",
        inputType: "insertText",
        bubbles: true,
      }),
    );
  });
  await page.keyboard.press("PageDown");
  await page.keyboard.press("Alt+ArrowLeft");
  await page.keyboard.press("Control+c");
  const legacyInput = "[ω∞\x1b[6~\x1b[1;3D\x03";
  await expect
    .poll(() => Buffer.concat(input).toString("utf8"))
    .toBe(legacyInput);

  sockets[0].send(Buffer.from("\x1b[>1u\r\nKEYBOARD_READY"));
  const screen = dialog.getByRole("group", {
    name: "Terminal-Ein- und Ausgabe",
  });
  await expect(screen).toContainText("KEYBOARD_READY");
  await optionKeyDown("λ", "KeyR", true);
  await page.keyboard.insertText("λ");
  await expect
    .poll(() => Buffer.concat(input).toString("utf8"))
    .toBe(legacyInput + "λ");

  await expect(
    dialog.getByRole("button", { name: "Schließen" }),
  ).toHaveAttribute("aria-keyshortcuts", "Control+Alt+Shift+T");
  await page.keyboard.press("Control+Alt+Shift+T");
  await expect(dialog).not.toBeVisible();
});

for (const variant of [
  { locale: "de", theme: "light", width: 1440, height: 1000 },
  { locale: "en", theme: "dark", width: 390, height: 844 },
]) {
  test(`wterm VM terminal: fullscreen, Unicode, PTY input, resize and lifecycle (${variant.locale})`, async ({
    page,
  }, testInfo) => {
    const label = (de: string, en: string) =>
      variant.locale === "en" ? en : de;
    await page.setViewportSize(variant);
    await page.addInitScript(({ locale, theme }) => {
      Object.defineProperty(navigator, "platform", { value: "Linux x86_64" });
      localStorage.setItem("zentrale-locale", locale);
      localStorage.setItem("zentrale-theme", theme);
    }, variant);
    await page.routeWebSocket("**/events?*", () => {});
    const sockets: WebSocketRoute[] = [];
    const input: Buffer[] = [];
    const sizes: { cols: number; rows: number }[] = [];
    // A mocked socket can report close again when effect cleanup calls close()
    // after an exit/error has already closed it. Count distinct sessions.
    const closed = new Set<WebSocketRoute>();
    await page.routeWebSocket("**/terminal/**", (socket) => {
      const url = new URL(socket.url());
      expect(url.pathname).toBe(`/terminal/${project.id}`);
      expect(url.searchParams.get("agent")).toBe(agent.id);
      expect(Number(url.searchParams.get("cols"))).toBeGreaterThan(1);
      expect(Number(url.searchParams.get("rows"))).toBeGreaterThan(1);
      sockets.push(socket);
      socket.onClose(() => {
        closed.add(socket);
      });
      socket.onMessage((data) => {
        const bytes = terminalInput(socket, data);
        if (bytes) input.push(bytes);
        if (typeof data === "string") {
          const message = JSON.parse(data);
          if (message.type === "resize") sizes.push(message);
        }
      });
      if (sockets.length === 3) {
        socket.send(
          JSON.stringify({
            type: "error",
            message: "terminal startup test failure",
          }),
        );
      } else {
        socket.send(JSON.stringify({ type: "status", status: "starting" }));
        if (sockets.length !== 1) {
          socket.send(JSON.stringify({ type: "status", status: "ready" }));
          socket.send(Buffer.from(`READY_${sockets.length}\r\n$ `));
        }
      }
    });
    await page.route("**/graphql", (route) => {
      const { query } = route.request().postDataJSON();
      const data = query.includes("status{")
        ? { status: { needsSetup: false, authenticated: true } }
        : isTranscriptQuery(query)
          ? {
              ...transcript,
              agent,
              messages: [],
              questions: [],
              jobs: [],
              recentMessages: [],
            }
          : query.includes("agents:conversations(workspaceId:")
            ? { project, agents }
            : config;
      return route.fulfill({ json: { data: bootstrapData(query, data) } });
    });
    await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
    const workspace = await openWorkspace(page);
    const launch = workspace.getByRole("button", {
      name: label("Terminal in der VM öffnen", "Open terminal in VM"),
      exact: true,
    });
    const vscode = workspace.getByRole("link", {
      name: label(
        "VS Code in neuem Tab öffnen ↗",
        "Open VS Code in a new tab ↗",
      ),
      exact: true,
    });
    await expect(launch).toBeVisible();
    await expect(vscode).toBeVisible();
    expect(sockets).toHaveLength(0);
    await launch.click();
    const dialog = page.getByRole("dialog", {
      name: label("VM-Terminal", "VM terminal"),
      exact: true,
    });
    const screen = dialog.getByRole("group", {
      name: label("Terminal-Ein- und Ausgabe", "Terminal input and output"),
      exact: true,
    });
    await expect.poll(() => sockets.length).toBe(1);
    await expect(dialog.getByRole("status")).toHaveText(
      label(
        "Terminal-Verbindung wird vorbereitet …",
        "Preparing terminal connection …",
      ),
    );
    for (const [phase, de, en] of [
      [
        "checking_environment",
        "Arbeitsumgebung wird geprüft …",
        "Checking workspace environment …",
      ],
      ["vm_starting", "VM wird gestartet …", "Starting VM …"],
      [
        "preparing_terminal",
        "Terminal-Aufruf wird vorbereitet …",
        "Preparing terminal invocation …",
      ],
      [
        "starting_terminal",
        "Terminal-Verbindung wird aufgebaut …",
        "Opening terminal connection …",
      ],
    ]) {
      sockets[0].send(JSON.stringify({ type: "status", status: phase }));
      await expect(dialog.getByRole("status")).toHaveText(label(de, en));
    }
    sockets[0].send(JSON.stringify({ type: "status", status: "ready" }));
    sockets[0].send(Buffer.from("READY_1\r\n$ "));
    await expect(screen).toContainText("READY_1");
    await expect
      .poll(async () => Math.round((await dialog.boundingBox())?.width ?? 0))
      .toBe(variant.width);
    await expect
      .poll(async () => Math.round((await dialog.boundingBox())?.height ?? 0))
      .toBe(variant.height);
    await expect(
      screen.getByRole("textbox", {
        name: label("Terminal-Eingabe", "Terminal input"),
        exact: true,
      }),
    ).toBeFocused();
    await page.keyboard.type("echo grüße");
    await page.keyboard.press("Enter");
    await page.keyboard.press("Control+c");
    await page.keyboard.press("Escape");
    await page.keyboard.press("Alt+b");
    await expect(dialog).toBeVisible();
    await expect
      .poll(() => Buffer.concat(input).toString("utf8"))
      .toContain("echo grüße\r\u0003\u001b\u001bb");
    await expect.poll(() => sizes.length).toBeGreaterThan(0);
    const before = sizes.at(-1)!;
    const dimensions =
      variant.locale === "en"
        ? { width: 480, height: 900 }
        : { width: 1200, height: 820 };
    await page.setViewportSize(dimensions);
    await expect.poll(() => sizes.at(-1)?.cols).not.toBe(before.cols);
    const unicode = Buffer.from("\r\nhello 🐧 ä\r\n");
    const split = unicode.indexOf(0xf0) + 1;
    sockets[0].send(unicode.subarray(0, split));
    sockets[0].send(unicode.subarray(split));
    await expect(screen).toContainText("hello 🐧 ä");
    await page.screenshot({
      path: testInfo.outputPath(`terminal-${variant.locale}.png`),
    });
    await page.keyboard.press("Alt+Shift+T");
    await expect(dialog).not.toBeVisible();
    await expect.poll(() => closed.size).toBe(1);
    await expect(chatActions(page)).toBeFocused();

    const reopened = await openWorkspace(page);
    await reopened
      .getByRole("button", {
        name: label("Terminal in der VM öffnen", "Open terminal in VM"),
        exact: true,
      })
      .press("Enter");
    await expect(screen).toContainText("READY_2");
    sockets[1].send(JSON.stringify({ type: "exit", code: 7 }));
    await expect(dialog.getByRole("status")).toContainText("7");
    await dialog
      .getByRole("button", {
        name: label("Erneut verbinden", "Reconnect"),
        exact: true,
      })
      .click();
    await expect(dialog.getByRole("alert")).toContainText(
      "terminal startup test failure",
    );
    await dialog
      .getByRole("button", {
        name: label("Erneut verbinden", "Reconnect"),
        exact: true,
      })
      .click();
    await expect(screen).toContainText("READY_4");
    // Reconnect the transport using the same logical shell and received-byte
    // cursor. A shell is replaced only by the explicit retry after exit/error.
    const identity = new URL(sockets[3].url()).searchParams.get("session");
    sockets[3].close({ code: 1000, reason: "transport closed" });
    await expect.poll(() => sockets.length).toBe(5);
    await expect(screen).toContainText("READY_5");
    await expect(screen).toContainText("READY_4");
    expect(new URL(sockets[4].url()).searchParams.get("session")).toBe(
      identity,
    );
    expect(
      Number(new URL(sockets[4].url()).searchParams.get("cursor")),
    ).toBeGreaterThan(0);
    await expect(dialog.getByRole("alert")).toHaveCount(0);
    await dialog
      .getByRole("button", { name: label("Schließen", "Close"), exact: true })
      .click();
    await expect(dialog).not.toBeVisible();
    await expect.poll(() => closed.size).toBe(5);
  });
}

// Browser services only. GPUI owns the view, routes and conversation state.
const input = document.querySelector("#draft");
const drafts = new Map();
const subscriptions = new Map();
let active = "",
  socket,
  receive,
  sequence = 0;

function send(value) {
  if (socket?.readyState === WebSocket.OPEN) socket.send(JSON.stringify(value));
}

export function watch(slot, query, variables) {
  const old = subscriptions.get(slot);
  if (old) send({ type: "unsubscribe", requestId: old.requestId });
  subscriptions.delete(slot);
  if (!query) return;
  const request = {
    type: "subscribe",
    requestId: String(++sequence),
    query,
    variables: JSON.parse(variables),
  };
  subscriptions.set(slot, request);
  send(request);
}

export function navigate(path) {
  if (path.startsWith("#")) location.hash = path;
  else location.assign(path);
}

export function download(agent, file) {
  const link = document.createElement("a");
  link.href =
    "/attachments/" +
    encodeURIComponent(agent) +
    "/" +
    encodeURIComponent(file) +
    "?download=1";
  link.download = "";
  link.click();
}

export function editor(agent, left, right) {
  if (active !== agent) {
    if (active) drafts.set(active, input.value);
    input.value = drafts.get(agent) ?? "";
    active = agent;
    input.placeholder = active.startsWith("answer/")
      ? "Eigene Antwort …"
      : "Nachricht schreiben …";
  }
  input.hidden = !agent;
  input.style.left = left + "px";
  input.style.right = right + "px";
  input.style.width = "calc(100% - " + (left + right) + "px)";
}

export function compose(queue) {
  if (!active || !input.value.trim()) return;
  const agentId = active;
  const text = input.value;
  const mode = queue ? "queue" : "steer";
  const previous = receipts.get(agentId);
  const id =
    previous?.text === text && previous.mode === mode
      ? previous.id
      : crypto.randomUUID();
  const receipt = { agentId, text, mode, id };
  receipts.set(agentId, receipt);
  queueMicrotask(() => receive("send", JSON.stringify(receipt)));
}

const receipts = new Map();
export async function mutate(query, variables) {
  const args = JSON.parse(variables);
  try {
    const r = await fetch("/graphql", {
      method: "POST",
      credentials: "same-origin",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ query, variables: args }),
    });
    if (r.status === 401) return location.replace("/");
    const body = await r.json();
    if (body.errors?.length) throw new Error(body.errors[0].message);
    if (!r.ok || !body.data) throw new Error("HTTP " + r.status);
    if (
      (body.data.submitInput?.id === args.id && args.id) ||
      body.data.answerQuestion
    ) {
      const owner = args.agentId ?? "answer/" + args.id;
      if (active === owner && input.value === args.text) input.value = "";
      if (drafts.get(owner) === args.text) drafts.delete(owner);
      receipts.delete(owner);
    }
    receive("done", JSON.stringify(body.data));
  } catch (error) {
    receive("failed", error.message);
  }
}

export function connect(handler) {
  receive = handler;
  const change = () => receive("route", location.hash);
  addEventListener("hashchange", change);
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      compose(e.ctrlKey || e.metaKey);
    }
  });
  let backoff = 1000;
  function open() {
    socket = new WebSocket(
      location.origin.replace(/^http/, "ws") + "/events?after=latest",
    );
    socket.onopen = () => {
      backoff = 1000;
      for (const request of subscriptions.values()) send(request);
      receive("connected", "");
    };
    socket.onmessage = ({ data }) => {
      const event = JSON.parse(data);
      if (event.type === "query_result") {
        for (const [slot, request] of subscriptions) {
          if (request.requestId !== event.requestId) continue;
          if (event.result.errors?.length)
            receive("error", event.result.errors[0].message);
          else receive(slot, JSON.stringify(event.result.data));
        }
      } else if (
        event.type === "response" ||
        event.type === "response_preview"
      ) {
        receive("frame", event.data);
      } else if (event.type === "response_reset") receive("reset", "");
    };
    socket.onclose = async () => {
      receive("offline", "");
      try {
        const r = await fetch("/graphql", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ query: "{status{authenticated}}" }),
        });
        if (
          r.status === 401 ||
          (await r.json()).data?.status?.authenticated === false
        )
          return location.replace("/");
      } catch {}
      setTimeout(open, backoff);
      backoff = Math.min(30000, backoff * 2);
    };
  }
  queueMicrotask(() => {
    document.querySelector("#startup").hidden = true;
    change();
    open();
  });
}

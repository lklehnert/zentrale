function smoothCanvasWheel() {
  const duration = 120;
  const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
  let animation;

  function cancel() {
    if (animation) cancelAnimationFrame(animation.frame);
    animation = undefined;
  }

  function samePosition({ target, clientX, clientY }) {
    return animation?.target === target &&
      Math.abs(animation.clientX - clientX) < 12 &&
      Math.abs(animation.clientY - clientY) < 12;
  }

  function draw(now) {
    const scroll = animation;
    if (reducedMotion.matches || !scroll.target.isConnected) {
      cancel();
      return;
    }
    const progress = Math.max(0, Math.min(1, (now - scroll.start) / duration));
    const offset = scroll.distance * (1 - (1 - progress) ** 3);
    const step = offset - scroll.offset;
    scroll.offset = offset;
    if (progress === 1) animation = undefined;
    else scroll.frame = requestAnimationFrame(draw);

    if (step === 0) return;
    scroll.target.dispatchEvent(new WheelEvent("wheel", {
      bubbles: true,
      cancelable: true,
      clientX: scroll.clientX,
      clientY: scroll.clientY,
      deltaMode: scroll.mode,
      deltaX: scroll.horizontal ? step : 0,
      deltaY: scroll.horizontal ? 0 : step,
    }));
  }

  document.addEventListener("wheel", event => {
    if (!event.isTrusted) return;
    const mode = event.deltaMode;
    const { target, clientX, clientY, deltaX, deltaY } = event;
    const horizontal = deltaX !== 0;
    const distance = horizontal ? deltaX : deltaY;
    const magnitude = Math.abs(distance);
    // Notched wheels send lines or coarse, whole-pixel steps. Leave precise
    // gestures and page-sized jumps on GPUI's direct input path.
    const coarse = mode === WheelEvent.DOM_DELTA_LINE || (
      mode === WheelEvent.DOM_DELTA_PIXEL && Number.isInteger(distance) &&
      magnitude >= 48 && magnitude < (horizontal ? target.clientWidth : target.clientHeight)
    );
    if (reducedMotion.matches || !target.matches('body > canvas[tabindex="-1"]') ||
        !coarse || distance === 0 || (horizontal && deltaY !== 0) ||
        event.ctrlKey || event.metaKey || event.altKey || event.shiftKey || event.buttons) {
      cancel();
      return;
    }

    event.preventDefault();
    event.stopPropagation();
    const remaining = samePosition(event) && animation.mode === mode &&
      animation.horizontal === horizontal && Math.sign(animation.distance) === Math.sign(distance)
      ? animation.distance - animation.offset
      : 0;
    cancel();
    animation = {
      target, clientX, clientY, mode, horizontal,
      distance: distance + remaining, offset: 0, start: performance.now(),
      frame: requestAnimationFrame(draw),
    };
  }, { capture: true, passive: false });

  document.addEventListener("pointermove", event => {
    if (animation && !samePosition(event)) cancel();
  }, { capture: true, passive: true });
  for (const type of ["pointerdown", "keydown", "visibilitychange"]) {
    document.addEventListener(type, cancel, { capture: true, passive: true });
  }
  window.addEventListener("hashchange", cancel);
  window.addEventListener("blur", cancel);
}

if (window.top === window && window.isSecureContext && "serviceWorker" in navigator) {
  navigator.serviceWorker.register("/pwa-sw.js").catch(console.warn);
}

smoothCanvasWheel();

globalThis.zentraleTikz = async () => ({
  url: new URL("./tikz-worker.js", import.meta.url),
  module: await WebAssembly.compileStreaming(fetch(new URL("./zentrale_tikz.wasm", import.meta.url))),
});

try {
  const status = fetch("/api", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ query: "status" }),
    cache: "no-store",
    redirect: "error",
  }).then(response => response.ok ? response.text() : undefined).catch(() => undefined);
  const web = import("./zentrale_web.js").then(async module => {
    await module.default();
    return module;
  });
  const [module, session] = await Promise.all([web, status]);
  await module.start(session);
} catch (error) {
  console.error(error);
  document.querySelector("#startup").firstChild.textContent =
    "Webansicht konnte nicht starten. ";
}

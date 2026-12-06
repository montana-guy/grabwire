// grabwire selection overlay.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const shot = document.getElementById("shot");
const dim = document.getElementById("dim");
const box = document.getElementById("box");
const hint = document.getElementById("hint");

// Custom protocols use a different URL form on Windows.
const SHOT_URL = navigator.userAgent.includes("Windows")
  ? "http://grab.localhost/shot"
  : "grab://localhost/shot";

let start = null;
const plog = (m) => invoke("log_from_page", { msg: String(m) }).catch(() => {});
window.addEventListener("error", (e) => plog("js error: " + e.message));
plog("overlay page loaded, url base " + SHOT_URL);

function reset() {
  start = null;
  box.style.display = "none";
  dim.style.display = "block";
  hint.style.display = "block";
}

function rectTo(e) {
  const x = Math.min(start.x, e.clientX);
  const y = Math.min(start.y, e.clientY);
  return { x, y, w: Math.abs(e.clientX - start.x), h: Math.abs(e.clientY - start.y) };
}

function draw(e) {
  const r = rectTo(e);
  Object.assign(box.style, { left: r.x + "px", top: r.y + "px", width: r.w + "px", height: r.h + "px" });
}

// Rust captured a new frame: load it, then ask to be shown.
listen("show-capture", (e) => {
  reset();
  plog("show-capture " + e.payload);
  shot.onload = () => { plog("screenshot loaded " + shot.naturalWidth + "x" + shot.naturalHeight); invoke("overlay_ready"); };
  shot.onerror = () => plog("screenshot FAILED to load from " + shot.src);
  shot.src = SHOT_URL + "?n=" + e.payload;
});

addEventListener("mousedown", (e) => {
  if (e.button === 2) { reset(); invoke("cancel_selection"); return; }
  if (e.button !== 0) return;
  start = { x: e.clientX, y: e.clientY };
  draw(e);
  box.style.display = "block";
  dim.style.display = "none";
  hint.style.display = "none";
});

addEventListener("mousemove", (e) => { if (start) draw(e); });

addEventListener("mouseup", async (e) => {
  if (!start || e.button !== 0) return;
  const r = rectTo(e);
  start = null;
  if (r.w < 4 || r.h < 4) { reset(); return; } // a click, not a box

  // Page pixels -> real screen pixels (fixes 125% / 150% Windows scaling).
  const sx = shot.naturalWidth / innerWidth;
  const sy = shot.naturalHeight / innerHeight;
  try {
    await invoke("finish_selection", {
      x: Math.round(r.x * sx),
      y: Math.round(r.y * sy),
      width: Math.max(1, Math.round(r.w * sx)),
      height: Math.max(1, Math.round(r.h * sy)),
    });
  } catch (err) {
    console.error("grabwire:", err);
  }
  reset();
});

addEventListener("keydown", (e) => {
  if (e.key === "Escape") { reset(); invoke("cancel_selection"); }
});

addEventListener("contextmenu", (e) => e.preventDefault());

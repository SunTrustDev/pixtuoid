// The live office's page: feeds the wasm office the server's lines, draws its
// frames, and hands it the pointer.
import init, { LiveOffice } from "/pixtuoid_web.js";

const $ = (id) => document.getElementById(id);
const canvas = $("office");
const ctx = canvas.getContext("2d", { alpha: false });
const status = $("status");
const tip = $("tip");

/** The engine paints at 30 fps, whatever the display's rate. */
const FRAME_MS = 1000 / 30;
/** How many layout units tall each zoom step frames: more units, more desks. */
const FRAMINGS = [80, 100, 130, 170, 220, 280];
const DEFAULT_ZOOM = 2;
/** Longer than the server's heartbeat: a silent stream is a dead one. */
const SILENCE_MS = 20_000;

const saved = (key) => {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
};
const save = (key, value) => {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Private browsing: the choice lasts as long as the page.
  }
};

let office;
let memory;
let zoom = FRAMINGS[Number(saved("zoom") ?? DEFAULT_ZOOM)] ? Number(saved("zoom") ?? DEFAULT_ZOOM) : DEFAULT_ZOOM;
/** The office's size in units, and CSS pixels per unit. */
let units = { w: 0, h: 0, css: 1 };
let pointer = null;
let due = 0;

function layOut() {
  const dpr = window.devicePixelRatio || 1;
  const pxW = Math.max(1, Math.round(innerWidth * dpr));
  const pxH = Math.max(1, Math.round(innerHeight * dpr));
  const [w, h, perUnit] = office.fit(pxW, pxH, FRAMINGS[zoom]);
  units = { w, h, css: perUnit / dpr };
  canvas.width = w * office.scale();
  canvas.height = h * office.scale();
  canvas.style.width = `${w * units.css}px`;
  canvas.style.height = `${h * units.css}px`;
  due = 0;
}

function draw(now) {
  if (!office.step(now, units.w, units.h)) return;
  // Rebuilt each frame: wasm memory moves when it grows.
  const pixels = new Uint8ClampedArray(memory.buffer, office.frame_ptr(), office.frame_len());
  if (pixels.length === canvas.width * canvas.height * 4) {
    ctx.putImageData(new ImageData(pixels, canvas.width, canvas.height), 0, 0);
  }
}

function frame() {
  requestAnimationFrame(frame);
  const now = Date.now();
  if (now < due) return;
  draw(now);
  showTip(now);
  showFloors();
  showDirectory();
  due = now + Math.max(FRAME_MS - 4, office.until_next_paint(now));
}

function unitAt(event) {
  const at = (n) => Math.max(0, Math.floor(n / units.css));
  return { x: at(event.clientX), y: at(event.clientY), px: event.clientX, py: event.clientY };
}

function showTip(now) {
  const said = pointer && office.tooltip(pointer.x, pointer.y, now);
  const { bg, ink, act, rows } = said ? JSON.parse(said) : { act: false, rows: [] };
  canvas.classList.toggle("acts", act);
  tip.hidden = rows.length === 0;
  if (tip.hidden) return;
  tip.style.background = bg;
  tip.style.color = ink;
  tip.replaceChildren(
    ...rows.map((row) => {
      const line = document.createElement("div");
      line.append(
        ...row.map(({ text, color, bold }) => {
          const run = document.createElement("span");
          run.textContent = text;
          if (color) run.style.color = color;
          if (bold) run.style.fontWeight = "bold";
          return run;
        }),
      );
      return line;
    }),
  );
  // Right of and below the pointer, flipped where it would leave the window.
  const { width, height } = tip.getBoundingClientRect();
  const x = pointer.px + 16 + width > innerWidth ? pointer.px - width - 8 : pointer.px + 16;
  const y = pointer.py + 16 + height > innerHeight ? pointer.py - height - 8 : pointer.py + 16;
  tip.style.translate = `${Math.max(0, x)}px ${Math.max(0, y)}px`;
}

let shownFloors = "";
function showFloors() {
  const [floor, floors] = [office.floor(), office.floors()];
  const text = `F${floor + 1}/${floors}`;
  if (text === shownFloors) return;
  shownFloors = text;
  $("floors").hidden = floors < 2;
  $("floor").value = text;
  $("down").disabled = floor === 0;
  $("up").disabled = floor + 1 >= floors;
}

let shownDirectory = "";
/** Which project is on which floor; hidden while one floor holds everyone. */
function showDirectory() {
  const text = office.directory();
  const key = `${office.floor()} ${text}`;
  if (key === shownDirectory) return;
  shownDirectory = key;
  const rows = JSON.parse(text);
  const directory = $("directory");
  directory.hidden = rows.length < 2;
  const focused = document.activeElement?.dataset?.floor;
  directory.replaceChildren(
    ...rows.map(({ floor, projects }) => {
      const row = document.createElement("button");
      row.type = "button";
      row.dataset.floor = floor;
      if (floor === office.floor()) row.setAttribute("aria-current", "true");
      row.onclick = () => goTo(floor);
      const number = document.createElement("span");
      number.className = "number";
      number.textContent = `F${floor + 1}`;
      const list = document.createElement("span");
      list.className = "projects";
      list.append(
        ...projects.map(({ name, color, agents, running, waiting }) => {
          const project = document.createElement("span");
          project.className = "project";
          if (color) project.style.setProperty("--zone", color);
          const label = document.createElement("span");
          label.className = "name";
          label.textContent = name;
          const count = document.createElement("span");
          count.className = waiting ? "count waiting" : "count";
          count.textContent = waiting ? `${waiting} waiting` : running ? `${agents} · ${running} working` : `${agents}`;
          count.title = `${agents} agents, ${running} working, ${waiting} waiting for you`;
          project.append(label, count);
          return project;
        }),
      );
      row.append(number, list);
      return row;
    }),
  );
  if (focused) directory.querySelector(`[data-floor="${focused}"]`)?.focus();
}

function goTo(floor) {
  if (floor < 0 || floor >= office.floors()) return;
  office.go_to(floor, Date.now());
  due = 0;
}

const goBy = (step) => goTo(office.floor() + step);

function zoomBy(step) {
  const to = zoom + step;
  if (!FRAMINGS[to]) return;
  zoom = to;
  save("zoom", String(zoom));
  layOut();
}

let hush;
/** Say `text` for a moment. */
function say(text) {
  status.textContent = text;
  clearTimeout(hush);
  hush = setTimeout(() => {
    hush = undefined;
    status.textContent = "";
  }, 2500);
}

/** Ask the server for the terminal of the agent `id`. */
async function openTerminal(id) {
  try {
    const reply = await fetch(`/focus/${id}`, { method: "POST", headers: { "X-Pixtuoid": "1" } });
    if (!reply.ok) say("No terminal found for this agent");
  } catch {
    say("The office is offline");
  }
}

function connect() {
  let events;
  let silence;
  const lost = () => {
    office.set_offline(true);
    due = 0;
    document.title = "pixtuoid (offline)";
  };
  const open = () => {
    events?.close();
    events = new EventSource("/events");
    const listen = () => {
      clearTimeout(silence);
      silence = setTimeout(() => {
        lost();
        open();
      }, SILENCE_MS);
    };
    listen();
    events.onmessage = ({ data }) => {
      listen();
      try {
        office.apply(data, Date.now());
      } catch (error) {
        // Another version's server: this page is the old one.
        status.textContent = `Reload the page: ${error.message}`;
        return;
      }
      if (!hush) status.textContent = "";
      office.set_offline(false);
      due = 0;
      const [waiting, running] = office.tally();
      document.title = waiting ? `(${waiting}!) pixtuoid` : running ? `(${running}) pixtuoid` : "pixtuoid";
    };
    // The browser retries by itself, unless it gave up.
    events.onerror = () => {
      lost();
      if (events.readyState === EventSource.CLOSED) setTimeout(open, 2000);
    };
  };
  open();
}

let asleep;
function wake() {
  document.body.classList.add("awake");
  clearTimeout(asleep);
  asleep = setTimeout(() => document.body.classList.remove("awake"), 2500);
}

function listen() {
  addEventListener("resize", layOut);
  addEventListener("pointermove", (event) => {
    wake();
    pointer = event.target === canvas ? unitAt(event) : null;
    due = 0;
  });
  document.addEventListener("pointerleave", () => {
    pointer = null;
    due = 0;
  });
  canvas.addEventListener("click", (event) => {
    const { x, y } = unitAt(event);
    const agent = office.agent_at(x, y);
    if (agent) openTerminal(agent);
    const url = office.click(x, y, Date.now());
    if (url) window.open(url, "_blank", "noopener");
    due = 0;
  });
  const fullScreen = () =>
    document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen();
  $("up").onclick = () => goBy(1);
  $("down").onclick = () => goBy(-1);
  $("in").onclick = () => zoomBy(-1);
  $("out").onclick = () => zoomBy(1);
  $("full").onclick = fullScreen;
  addEventListener("keydown", (event) => {
    if (event.ctrlKey || event.metaKey || event.altKey || event.target.closest?.("select")) return;
    const act = {
      ArrowUp: () => goBy(1),
      ArrowDown: () => goBy(-1),
      "+": () => zoomBy(-1),
      "=": () => zoomBy(-1),
      "-": () => zoomBy(1),
      f: fullScreen,
    }[event.key];
    if (!act) return;
    event.preventDefault();
    wake();
    act();
  });

  const theme = $("theme");
  theme.append(...LiveOffice.themes().map((name) => new Option(name, name)));
  const chosen = saved("theme");
  if (chosen && LiveOffice.themes().includes(chosen)) {
    theme.value = chosen;
    office.set_theme(chosen);
  }
  theme.onchange = () => {
    office.set_theme(theme.value);
    save("theme", theme.value);
    due = 0;
  };

  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const still = () => {
    office.set_still(reduced.matches);
    due = 0;
  };
  reduced.addEventListener("change", still);
  still();
}

try {
  ({ memory } = await init({ module_or_path: "/pixtuoid_web_bg.wasm" }));
  office = new LiveOffice();
  listen();
  layOut();
  connect();
  frame();
} catch (error) {
  status.textContent = `The office could not open: ${error.message}`;
}

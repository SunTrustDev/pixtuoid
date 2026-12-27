// The live office's page: feeds the wasm office the lines `link.js` brings, draws
// its frames, and hands it the pointer. A browser tab and Orca's panel share it.
import { connect, day, focus, load, openPage, save } from "./link.js";
import init, { LiveOffice } from "./pixtuoid_web.js";

const $ = (id) => document.getElementById(id);
const stage = $("stage");
const canvas = $("office");
const ctx = canvas.getContext("2d", { alpha: false });
const status = $("status");
const tip = $("tip");

/** The engine paints at 30 fps, whatever the display's rate. */
const FRAME_MS = 1000 / 30;
/** A frame is followed by this many times its own cost of rest, which holds the
 * office to a fifth of a core on any machine and at any size. */
const REST = 4;
/** How many layout units tall each zoom step frames: more units, more desks. */
const FRAMINGS = [80, 100, 130, 170, 220, 280];
const DEFAULT_ZOOM = 2;
/** The least width a step frames, as a share of its height: a tall sidebar still
 * holds two desks side by side. */
const MIN_ASPECT = 0.6;

let office;
let memory;
let zoom = DEFAULT_ZOOM;
/** The office's size in units, and CSS pixels per unit. */
let units = { w: 0, h: 0, css: 1 };
let pointer = null;
/** When the next frame may be drawn, on `performance.now()`'s clock. */
let rested = 0;
let timer;
let queued;

function layOut() {
  const dpr = window.devicePixelRatio || 1;
  const pxW = Math.max(1, Math.round(stage.clientWidth * dpr));
  const pxH = Math.max(1, Math.round(stage.clientHeight * dpr));
  const least = FRAMINGS[zoom] * MIN_ASPECT;
  let framing = FRAMINGS[zoom];
  let fit = office.fit(pxW, pxH, framing);
  // The engine rounds to whole art pixels, so ask for more until it gives way.
  while (fit[0] < least && framing < pxH) {
    framing = Math.ceil(framing * 1.2);
    fit = office.fit(pxW, pxH, framing);
  }
  const [w, h, perUnit] = fit;
  units = { w, h, css: perUnit / dpr };
  canvas.width = w * office.scale();
  canvas.height = h * office.scale();
  canvas.style.width = `${w * units.css}px`;
  canvas.style.height = `${h * units.css}px`;
  // Resizing cleared the canvas: no rest before this one.
  rested = 0;
  paintIn(0);
}

function draw(now) {
  if (!office.step(now, units.w, units.h)) return;
  // Rebuilt each frame: wasm memory moves when it grows.
  const pixels = new Uint8ClampedArray(memory.buffer, office.frame_ptr(), office.frame_len());
  if (pixels.length === canvas.width * canvas.height * 4) {
    ctx.putImageData(new ImageData(pixels, canvas.width, canvas.height), 0, 0);
  }
}

/** Draw the next frame in `ms`, or once the last one has rested. */
function paintIn(ms) {
  clearTimeout(timer);
  timer = setTimeout(() => {
    cancelAnimationFrame(queued);
    queued = requestAnimationFrame(frame);
  }, Math.max(ms, rested - performance.now()));
}

function frame() {
  const began = performance.now();
  const now = Date.now();
  draw(now);
  showTip(now);
  showFloors();
  showDirectory();
  document.body.classList.toggle("replay", office.day_shown());
  const ended = performance.now();
  rested = ended + (ended - began) * REST;
  paintIn(Math.max(FRAME_MS - 4 - (ended - began), office.until_next_paint(now)));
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

/** How long the day plays. */
const REPLAY_MS = 60_000;

/** The whole company, or the floor again. */
function showBuilding() {
  office.show_building(!office.building_shown());
  paintIn(0);
}

let gathering = false;
/** Play the last day back, or stop. */
async function playDay() {
  if (office.day_shown()) {
    office.stop_day();
    paintIn(0);
    return;
  }
  if (gathering) return;
  gathering = true;
  say("Gathering the day…", 60_000);
  try {
    office.play_day(await day(), Date.now(), REPLAY_MS);
    say("", 0);
    paintIn(0);
  } catch {
    say("The day could not be read");
  } finally {
    gathering = false;
  }
}

function goTo(floor) {
  if (floor < 0 || floor >= office.floors()) return;
  office.show_building(false);
  office.go_to(floor, Date.now());
  paintIn(0);
}

function goBy(step) {
  if (!office.building_shown()) return goTo(office.floor() + step);
  office.steer_building(step > 0);
  paintIn(0);
}

/** Go into the floor picked in the building. */
function enter() {
  office.enter_building(Date.now());
  paintIn(0);
}

/** Out of the replay, then out of the building. */
function leave() {
  if (office.day_shown()) office.stop_day();
  else office.show_building(false);
  paintIn(0);
}

function zoomBy(step) {
  const to = zoom + step;
  if (!FRAMINGS[to]) return;
  zoom = to;
  save("zoom", String(zoom));
  layOut();
}

let hush;
/** Say `text` for `ms`. */
function say(text, ms = 2500) {
  status.textContent = text;
  clearTimeout(hush);
  hush = setTimeout(() => {
    hush = undefined;
    status.textContent = "";
  }, ms);
}

async function openTerminal(id) {
  say("Opening the terminal…", 30_000);
  try {
    if (await focus(id)) say("", 0);
    else say("No terminal found for this agent");
  } catch {
    say("The office is offline");
  }
}

/** Open the terminal of whoever has waited for the user longest. */
function openFirst() {
  const id = office.first_in_line(Date.now());
  if (id) openTerminal(id);
  else say("Nobody waits for you");
}

function lost() {
  office.set_offline(true);
  paintIn(0);
  document.title = "pixtuoid (offline)";
}

function signals(data) {
  office.set_signals(data);
  paintIn(0);
}

function line(data) {
  try {
    office.apply(data, Date.now());
  } catch (error) {
    // Another version's server: this page is the old one.
    status.textContent = `Reload the page: ${error.message}`;
    return;
  }
  if (!hush) status.textContent = "";
  office.set_offline(false);
  paintIn(0);
  const [waiting, running] = office.tally();
  document.title = waiting ? `(${waiting}!) pixtuoid` : running ? `(${running}) pixtuoid` : "pixtuoid";
}

let asleep;
function wake() {
  document.body.classList.add("awake");
  clearTimeout(asleep);
  asleep = setTimeout(() => document.body.classList.remove("awake"), 2500);
}

function listen(kept) {
  new ResizeObserver(layOut).observe(stage);
  addEventListener("pointermove", (event) => {
    wake();
    pointer = event.target === canvas ? unitAt(event) : null;
    showTip(Date.now());
  });
  document.addEventListener("pointerleave", () => {
    pointer = null;
    showTip(Date.now());
  });
  canvas.addEventListener("click", (event) => {
    if (office.building_shown()) {
      const scale = canvas.width / canvas.clientWidth;
      const floor = office.building_at(Math.floor(event.offsetX * scale), Math.floor(event.offsetY * scale), true);
      if (floor !== undefined) enter();
      return;
    }
    const { x, y } = unitAt(event);
    const agent = office.agent_at(x, y);
    if (agent) openTerminal(agent);
    const url = office.click(x, y, Date.now());
    if (url) openPage(url);
    paintIn(0);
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
      b: showBuilding,
      r: playDay,
      w: openFirst,
      Escape: office.day_shown() || office.building_shown() ? leave : undefined,
      Enter: office.building_shown() && !event.target.closest?.("button") ? enter : undefined,
    }[event.key];
    if (!act) return;
    event.preventDefault();
    wake();
    act();
  });

  const theme = $("theme");
  theme.append(...LiveOffice.themes().map((name) => new Option(name, name)));
  if (LiveOffice.themes().includes(kept.theme)) {
    theme.value = kept.theme;
    office.set_theme(kept.theme);
  }
  theme.onchange = () => {
    office.set_theme(theme.value);
    save("theme", theme.value);
    paintIn(0);
  };

  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const still = () => {
    office.set_still(reduced.matches);
    paintIn(0);
  };
  reduced.addEventListener("change", still);
  still();
}

try {
  const [exports, kept] = await Promise.all([
    init({ module_or_path: new URL("./pixtuoid_web_bg.wasm", import.meta.url) }),
    load(["zoom", "theme"]),
  ]);
  memory = exports.memory;
  if (FRAMINGS[kept.zoom]) zoom = Number(kept.zoom);
  office = new LiveOffice();
  layOut();
  listen(kept);
  connect({ line, signals, lost });
} catch (error) {
  status.textContent = `The office could not open: ${error.message}`;
}

// How Orca's panel reaches `pixtuoid web`: through the plugin's worker, as a panel
// has no network. The same exports as crates/pixtuoid/src/web/link.js.
const { host, plugin, storage } = window.orca;

/** The kept values of `keys`. */
export async function load(keys) {
  const values = await Promise.all(keys.map((key) => storage.get(key)));
  return Object.fromEntries(keys.map((key, i) => [key, values[i]]));
}

export function save(key, value) {
  void storage.set(key, value);
}

/** Hand `line` each scene the worker passes on, and call `lost` when pixtuoid goes. */
export async function connect({ line, lost }) {
  const take = (scene) => (scene.line ? line(scene.line) : lost());
  plugin.on("office.changed", take);
  take(await plugin.request("office.latest", null));
}

/** Show the terminal of the agent `id`; whether one was found. */
export async function focus(id) {
  return (await plugin.request("office.focus", { id })).found;
}

export function openPage(url) {
  void host.call("shell.openExternal", { url });
}

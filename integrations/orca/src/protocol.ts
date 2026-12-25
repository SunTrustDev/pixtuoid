// What the panel (panel/link.js) and the worker say to each other.
import type {} from 'orca'

declare module 'orca' {
  interface PluginRequests {
    /** The newest scene, `null` while pixtuoid is away. */
    'office.latest': { input: null; output: { line: string | null } }
    /** Show the terminal of the agent `id`. */
    'office.focus': { input: { id: string }; output: { found: boolean } }
  }
  interface PluginPanelEvents {
    /** The scene changed; `null` once pixtuoid is away. */
    'office.changed': { line: string | null }
  }
}

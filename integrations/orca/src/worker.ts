// Follows `pixtuoid web`, starting it when none runs, and tells the status bar
// and the panel, which has no network of its own.
import { execFile, spawn, type ChildProcess } from 'node:child_process'
import { existsSync } from 'node:fs'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'
import type { OrcaWorkerApi } from 'orca/worker'
import { follow, statusOf, type Status } from './office'

/** `pixtuoid web`'s own default. */
const SERVER = 'http://127.0.0.1:47821'
const FIRST_RETRY_MS = 500
const LAST_RETRY_MS = 30_000

const root = fileURLToPath(new URL('..', import.meta.url))
/** An installed plugin lives under `plugins/<key>/`; a folder loaded in place is `local`. */
const pluginKey = /[\\/]plugins[\\/]([^\\/]+\.pixtuoid)[\\/]/.exec(root)?.[1] ?? 'local.pixtuoid'

const stop = new AbortController()

/** The program the build put in the plugin, else the one on PATH. */
function program(): string {
  const own = `${root}bin/${process.platform === 'win32' ? 'pixtuoid.exe' : 'pixtuoid'}`
  return existsSync(own) ? own : 'pixtuoid'
}

export default function activate(orca: OrcaWorkerApi): void {
  let latest: string | null = null
  let signals: string | null = null
  let shown = ''
  let server: ChildProcess | undefined
  let complaint = ''

  const show = (status: Status) => {
    const key = JSON.stringify(status)
    if (key === shown) return
    shown = key
    orca.host.call('statusBar.update', { id: 'agents', ...status }).catch((error: Error) => {
      shown = ''
      orca.log(`status bar: ${error.message}`)
    })
  }

  const publish = (line: string | null) => {
    latest = line
    orca.panels.post('office.changed', { line })
    show(line ? statusOf(line) : { text: 'Office', tone: 'neutral', tooltip: complaint || 'pixtuoid is starting…' })
  }

  const start = () => {
    // It quits when its standard input closes, so not even a killed Orca leaves it behind.
    const child = spawn(program(), ['web', '--until-eof'], {
      stdio: ['pipe', 'ignore', 'pipe'],
      windowsHide: true
    })
    server = child
    let said = ''
    child.stderr.on('data', (bytes: Buffer) => (said = (said + bytes).slice(-400)))
    const gone = (why: string) => {
      if (server !== child) return
      server = undefined
      if (stop.signal.aborted) return
      complaint = `pixtuoid stopped: ${why}`.trim().slice(0, 256)
      orca.log(complaint)
    }
    child.on('error', (error) => gone(error.message))
    child.on('exit', (code) => gone(said.trim() || `exit code ${code}`))
  }

  const run = async () => {
    let retry = FIRST_RETRY_MS
    while (!stop.signal.aborted) {
      try {
        await follow(
          SERVER,
          {
            line: (line) => {
              retry = FIRST_RETRY_MS
              complaint = ''
              publish(line)
            },
            signals: (json) => {
              signals = json
              orca.panels.post('office.signals', { json })
            }
          },
          stop.signal
        )
      } catch (error) {
        // Refused until it listens; anything else is worth a line in the log.
        if (latest) orca.log(`the stream ended: ${(error as Error).message}`)
      }
      if (stop.signal.aborted) break
      publish(null)
      if (!server) start()
      await sleep(retry, undefined, { signal: stop.signal }).catch(() => undefined)
      retry = Math.min(retry * 2, LAST_RETRY_MS)
    }
    server?.stdin?.end()
  }

  orca.panels.handle('office.latest', () => ({ line: latest, signals }))
  orca.panels.handle('office.day', async () => {
    const reply = await fetch(`${SERVER}/day`, { headers: { 'X-Pixtuoid': '1' } }).catch(() => null)
    return { json: reply?.ok ? await reply.text() : null }
  })
  orca.panels.handle('office.focus', async ({ id }) => {
    if (!/^\d+$/.test(id)) return { found: false }
    const reply = await fetch(`${SERVER}/focus/${id}`, { method: 'POST', headers: { 'X-Pixtuoid': '1' } })
    return { found: reply.ok }
  })
  orca.commands.register('pixtuoid.open', async () => {
    await promisify(execFile)('orca', ['plugin', 'open', pluginKey, '--panel', 'office', '--json'], {
      windowsHide: true
    })
  })
  void run()
}

export function deactivate(): void {
  stop.abort()
}

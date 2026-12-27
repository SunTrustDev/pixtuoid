// What the worker reads of `pixtuoid web`: its stream of scenes, and who in one
// is working or waiting.

/** Longer than the server's heartbeat: a silent stream is a dead one. */
const SILENCE_MS = 20_000

const TOOLTIP_MAX = 256

/** An agent as `remote::encode_local` writes it, the fields read here. */
interface Agent {
  label?: string
  cwd_basename?: string
  project?: string
  activity: { state: string }
}

export interface Status {
  text: string
  tone: 'neutral' | 'accent' | 'warning'
  tooltip: string
}

/** What the status bar says of the scene `line` holds. */
export function statusOf(line: string): Status {
  const { agents } = JSON.parse(line) as { agents: Agent[] }
  const waiting = agents.filter((agent) => agent.activity.state === 'requires_action')
  const working = agents.filter((agent) => agent.activity.state === 'running').length
  const counts = [
    working && `${working} working`,
    waiting.length && `${waiting.length} waiting`
  ].filter(Boolean)
  const names = waiting.map(({ label, cwd_basename, project }) => {
    const name = label ?? cwd_basename ?? 'An agent'
    return project ? `${name} (${project})` : name
  })
  const tooltip = names.length ? `Waiting for you: ${names.join(', ')}` : `${agents.length} agents in the office`
  return {
    text: counts.join(' · ') || (agents.length ? `${agents.length} idle` : 'Office'),
    tone: waiting.length ? 'warning' : working ? 'accent' : 'neutral',
    tooltip: tooltip.length > TOOLTIP_MAX ? `${tooltip.slice(0, TOOLTIP_MAX - 1)}…` : tooltip
  }
}

export interface ServerEvent {
  /** Its `event`, `message` for one that names none. */
  name: string
  data: string
}

/** Each server-sent event in `chunks`, however they are cut. */
export async function* events(chunks: AsyncIterable<Uint8Array>): AsyncGenerator<ServerEvent> {
  const decoder = new TextDecoder()
  let rest = ''
  for await (const bytes of chunks) {
    const whole = (rest + decoder.decode(bytes, { stream: true })).split('\n\n')
    rest = whole.pop() ?? ''
    for (const event of whole) {
      const field = (name: string) =>
        event.split('\n').find((row) => row.startsWith(`${name}: `))?.slice(name.length + 2)
      const data = field('data')
      if (data) yield { name: field('event') ?? 'message', data }
    }
  }
}

/** Hand `on` each scene `server` streams and its signals, until it ends, goes silent or `stop` aborts. */
export async function follow(
  server: string,
  on: { line: (line: string) => void; signals: (json: string) => void },
  stop: AbortSignal
): Promise<void> {
  const silent = new AbortController()
  let timer = setTimeout(() => silent.abort(), SILENCE_MS)
  try {
    const reply = await fetch(`${server}/events`, { signal: AbortSignal.any([stop, silent.signal]) })
    if (!reply.ok || !reply.body) throw new Error(`pixtuoid answered ${reply.status}`)
    for await (const { name, data } of events(reply.body)) {
      clearTimeout(timer)
      timer = setTimeout(() => silent.abort(), SILENCE_MS)
      if (name === 'message') on.line(data)
      else if (name === 'signals') on.signals(data)
    }
  } finally {
    clearTimeout(timer)
  }
}

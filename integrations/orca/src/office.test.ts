import { assert, test } from 'orca/testing'
import { events, statusOf } from './office'

const scene = (...states: string[]) =>
  JSON.stringify({
    agents: states.map((state, i) => ({ label: `om·${i}`, project: 'app', activity: { state } }))
  })

test('an agent waiting for the person outranks those at work', () => {
  assert.deepEqual(statusOf(scene('running', 'requires_action', 'running', 'idle')), {
    text: '2 working · 1 waiting',
    tone: 'warning',
    tooltip: 'Waiting for you: om·1 (app)'
  })
  assert.equal(statusOf(scene('running', 'idle')).text, '1 working')
  assert.equal(statusOf(scene('idle', 'idle')).text, '2 idle')
  assert.equal(statusOf(scene()).text, 'Office')
})

test('a crowd waiting still fits the tooltip Orca takes', () => {
  const crowd = statusOf(scene(...Array<string>(40).fill('requires_action')))
  assert.equal(crowd.tooltip.length, 256)
})

test('a scene cut between two reads arrives whole', async () => {
  const bytes = Buffer.from('retry: 1000\n\ndata: {"a":"è"}\n\ndata: {"b":2}\n\ndata: {"cut')
  const inside = bytes.indexOf(0xc3) + 1
  async function* chunks() {
    yield bytes.subarray(0, inside)
    yield bytes.subarray(inside)
  }
  const lines: string[] = []
  for await (const { data } of events(chunks())) lines.push(data)
  assert.deepEqual(lines, ['{"a":"è"}', '{"b":2}'])
})

test('what comes beside a scene is not taken for one', async () => {
  async function* chunks() {
    yield Buffer.from('event: signals\ndata: {"talks":[]}\n\ndata: {"agents":[]}\n\n')
  }
  const names: string[] = []
  for await (const { name } of events(chunks())) names.push(name)
  assert.deepEqual(names, ['signals', 'message'])
})

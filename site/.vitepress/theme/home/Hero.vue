<script setup>
import { computed, markRaw, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import { withBase } from 'vitepress'
import facts from '../../../.content/home.json'
import { Wire, scenarios } from './sim.js'
import { pretty } from './json.js'

const WIDTHS = { request: 30, response: 30, event: 30, delta: 9, minor: 16, ask: 40, terminal: 172 }
const INSTALL = 'npm install -g @oxap/cli'

const list = scenarios(facts)
const marks = reactive([])
const pinned = ref(null)
const hovered = ref(null)
const span = ref(1200)
const offset = ref(0)
const panned = ref(false)
const dragging = ref(false)
const live = ref(false)
const still = ref(false)
const copied = ref(false)
const announce = ref('')
const state = reactive({ open: false, active: null, queued: null, waiting: false, full: false })
const band = ref(null)
const tape = ref(null)
const seen = ref(null)

let wire = null
let observer = null
let cursor = 0
let drag = null
const timers = new Set()

function form(entry) {
  const type = entry.envelope.type
  if (entry.terminal) return 'terminal'
  if (type === 'content.delta') return 'delta'
  if (type === 'content.completed') return 'minor'
  if (type === 'action.permission.requested') return 'ask'
  return entry.kind
}

function sync() {
  state.open = wire.open
  state.active = wire.active
  state.queued = wire.queued[0] ?? null
  state.waiting = Boolean(wire.waiting())
  state.full = !wire.canSubmit()
}

function emit(entry) {
  const shape = form(entry)
  const type = entry.envelope.type
  marks.push({
    index: entry.index,
    envelope: markRaw(entry.envelope),
    type,
    kind: entry.kind,
    form: shape,
    x: cursor,
    width: WIDTHS[shape],
    run: entry.run,
    sequence: shape === 'delta' || shape === 'minor' ? null : entry.envelope.sequence ?? null,
    outcome: entry.terminal ? type.slice(4) : null
  })
  cursor += WIDTHS[shape]
  if (type === 'action.permission.requested') announce.value = `Run ${entry.run} is paused. It needs your answer before it can use ${entry.envelope.payload.title.toLowerCase()}.`
  else if (entry.terminal) announce.value = `Run ${entry.run} ${type.slice(4)}.`
  sync()
}

function wait(ms) {
  return new Promise(resolve => {
    const timer = setTimeout(() => {
      timers.delete(timer)
      resolve()
    }, still.value && !live.value ? 0 : ms)
    timers.add(timer)
  })
}

const head = computed(() => {
  const last = marks[marks.length - 1]
  if (!last) return 0
  return last.form === 'terminal' ? last.x + 44 : last.x + last.width
})
const current = computed(() => hovered.value ?? pinned.value ?? (marks.length ? marks.length - 1 : null))
const shown = computed(() => (current.value === null ? null : marks[current.value]))
const rows = computed(() => (shown.value ? pretty(shown.value.envelope) : []))
const lead = ref(24)
const flag = computed(() => {
  if (!shown.value) return 0
  const width = shown.value.type.length * 7.3 + 18
  return Math.max(offset.value - lead.value + 6, Math.min(shown.value.x, offset.value + span.value - width - 6))
})

watch([head, span, pinned, panned], () => {
  if (panned.value) return
  if (pinned.value === null) {
    offset.value = Math.max(0, head.value - span.value + Math.max(160, span.value * 0.2))
    return
  }
  const x = marks[pinned.value].x - offset.value
  if (x < 24) offset.value = Math.max(0, marks[pinned.value].x - 48)
  else if (x > span.value - 72) offset.value = marks[pinned.value].x - span.value + 96
})

const turns = computed(() => {
  const out = []
  const requests = new Map()
  const runs = new Map()
  const calls = new Map()
  for (const mark of marks) {
    const envelope = mark.envelope
    const payload = envelope.payload
    const turn = runs.get(envelope.run_id)
    switch (envelope.type) {
      case 'session.message.submit.request': {
        const opened = { key: envelope.id, run: null, prompt: payload.messages[0].content, at: mark.index, queued: false, items: [], end: null }
        requests.set(envelope.id, opened)
        out.push(opened)
        break
      }
      case 'session.message.submit.response': {
        const opened = requests.get(envelope.in_reply_to)
        opened.run = payload.run_id
        opened.queued = payload.admission === 'queued'
        opened.admitted = mark.index
        runs.set(payload.run_id, opened)
        break
      }
      case 'run.started':
        turn.queued = false
        break
      case 'content.delta': {
        let text = turn.items.find(item => item.message === payload.message_id)
        if (!text) {
          text = { kind: 'text', message: payload.message_id, chunks: [] }
          turn.items.push(text)
        }
        text.chunks.push({ text: payload.part.text, at: mark.index })
        break
      }
      case 'action.call.requested': {
        const call = { kind: 'tool', id: payload.tool_call_id, name: payload.name, input: Object.values(payload.arguments_json)[0], at: mark.index, ask: null, state: 'requested', result: null }
        calls.set(call.id, call)
        turn.items.push(call)
        break
      }
      case 'action.permission.requested':
        calls.get(payload.tool_call_id).ask = { at: mark.index, state: 'pending' }
        break
      case 'action.permission.resolved': {
        const call = calls.get(payload.tool_call_id)
        call.ask.state = payload.outcome === 'cancelled' ? 'cancelled' : payload.granted ? 'allowed' : 'denied'
        call.ask.settled = mark.index
        break
      }
      case 'action.call.started':
        calls.get(payload.tool_call_id).state = 'running'
        break
      case 'action.call.completed': {
        const call = calls.get(payload.tool_call_id)
        call.state = 'completed'
        call.result = JSON.stringify(payload.result)
        call.settled = mark.index
        break
      }
      case 'action.call.cancelled': {
        const call = calls.get(payload.tool_call_id)
        call.state = 'cancelled'
        call.settled = mark.index
        break
      }
      case 'run.completed':
      case 'run.cancelled':
        turn.end = { at: mark.index, outcome: envelope.type.slice(4) }
        turn.queued = false
        break
    }
  }
  return out
})

const hint = computed(() => {
  if (!state.open) return 'Opening a session.'
  if (state.waiting) return 'The run is paused on the line until you answer.'
  if (state.queued) return 'One run is queued. This endpoint queues one at a time.'
  if (state.active) return 'Send another message and it queues behind this run.'
  return 'Send a message. Then point at the line, or at the words.'
})

function origin(mark) {
  return mark.kind === 'request' ? 'client to agent' : 'agent to client'
}

function describe(mark) {
  const sequence = mark.sequence === null ? '' : `, sequence ${mark.sequence}`
  return `${mark.index + 1}. ${mark.type}, ${origin(mark)}${sequence}`
}

function lit(at) {
  return current.value === at && (hovered.value !== null || pinned.value !== null)
}

function point(at) {
  hovered.value = at
}

function release() {
  hovered.value = null
}

function pin(at) {
  if (drag?.moved) return
  pinned.value = pinned.value === at ? null : at
}

function follow() {
  pinned.value = null
  panned.value = false
}

function grab(event) {
  if (event.pointerType === 'mouse' && event.button !== 0) return
  drag = { id: event.pointerId, x: event.clientX, from: offset.value, moved: false }
}

function slide(event) {
  if (!drag || drag.id !== event.pointerId) return
  if (event.buttons === 0) {
    drag = null
    dragging.value = false
    return
  }
  const moved = event.clientX - drag.x
  if (!drag.moved && Math.abs(moved) < 6) return
  if (!drag.moved) band.value.setPointerCapture(event.pointerId)
  drag.moved = true
  dragging.value = true
  hovered.value = null
  const next = Math.min(Math.max(0, head.value - 120), Math.max(0, drag.from - moved))
  if (next !== offset.value) panned.value = true
  offset.value = next
}

function drop() {
  if (!drag) return
  const held = drag
  dragging.value = false
  setTimeout(() => {
    if (drag === held) drag = null
  }, 0)
}

function submit(id) {
  if (!wire || state.full) return
  live.value = true
  follow()
  wire.submit(id)
  sync()
}

function answer(choice) {
  live.value = true
  wire?.answer(choice)
  sync()
}

function cancel(id) {
  live.value = true
  wire?.cancel(id)
  sync()
}

function keys(event) {
  if (!marks.length) return
  const last = marks.length - 1
  const from = pinned.value ?? last
  const moves = { ArrowLeft: Math.max(0, from - 1), ArrowRight: Math.min(last, from + 1), Home: 0, End: last }
  if (event.key in moves) {
    event.preventDefault()
    hovered.value = null
    panned.value = false
    pinned.value = moves[event.key]
  } else if (event.key === 'Escape') {
    follow()
  }
}

async function copy() {
  try {
    await navigator.clipboard.writeText(INSTALL)
    copied.value = true
    const timer = setTimeout(() => {
      timers.delete(timer)
      copied.value = false
    }, 1600)
    timers.add(timer)
  } catch {
    copied.value = false
  }
}

function measure() {
  if (!band.value || !tape.value) return
  lead.value = tape.value.offsetLeft
  span.value = band.value.clientWidth - lead.value
}

watch(() => marks.length, () => {
  requestAnimationFrame(() => {
    if (seen.value) seen.value.scrollTop = seen.value.scrollHeight
  })
})

onMounted(async () => {
  still.value = window.matchMedia('(prefers-reduced-motion: reduce)').matches
  measure()
  observer = new ResizeObserver(measure)
  observer.observe(band.value)
  wire = new Wire({ list, wait, emit, change: sync })
  await wait(700)
  await wire.connect()
  sync()
  await wait(260)
  if (!wire.closed && wire.active === null && marks.length === 6) {
    wire.submit(list[0].id)
    sync()
  }
})

onBeforeUnmount(() => {
  wire?.close()
  observer?.disconnect()
  for (const timer of timers) clearTimeout(timer)
})
</script>

<template>
  <section class="ox-hero" :class="{ 'is-waiting': state.waiting, 'is-idle': state.open && !state.active }" :style="{ '--ox-head': `${head - offset}px` }">
    <h1 class="ox-title">
      <span class="ox-title-top">One protocol between whatever drives an&nbsp;agent </span>
      <span class="ox-title-bottom">and whatever runs&nbsp;it.</span>
    </h1>

    <div class="ox-seen-wrap">
      <div ref="seen" class="ox-seen">
        <p v-if="!turns.length" class="ox-quiet">What a person sees appears up here. What crosses the line appears on it.</p>
        <div v-for="turn in turns" :key="turn.key" class="ox-turn">
          <p class="ox-you" :class="{ 'is-lit': lit(turn.at) }" @pointerenter="point(turn.at)" @pointerleave="release">
            <span class="ox-who">you</span>{{ turn.prompt }}
          </p>
          <p v-if="turn.queued" class="ox-note" :class="{ 'is-lit': lit(turn.admitted) }" @pointerenter="point(turn.admitted)" @pointerleave="release">
            <span class="ox-who">{{ turn.run }}</span>Queued behind {{ state.active }}.
            <button type="button" class="ox-link" @click="cancel(turn.run)">Cancel it</button>
          </p>
          <template v-for="item in turn.items" :key="item.message ?? item.id">
            <p v-if="item.kind === 'text'" class="ox-said">
              <span class="ox-who">agent</span><span v-for="chunk in item.chunks" :key="chunk.at" class="ox-chunk" :class="{ 'is-lit': lit(chunk.at) }" @pointerenter="point(chunk.at)" @pointerleave="release">{{ chunk.text }}</span>
            </p>
            <div v-else class="ox-tool">
              <p class="ox-tool-line" :class="{ 'is-lit': lit(item.at) || lit(item.settled) }" @pointerenter="point(item.settled ?? item.at)" @pointerleave="release">
                <span class="ox-who">{{ item.name.toLowerCase() }}</span><code>{{ item.input }}</code>
                <span v-if="item.state === 'completed'" class="ox-result">{{ item.result }}</span>
                <span v-else-if="item.state === 'cancelled'" class="ox-result">{{ item.ask?.state === 'denied' ? 'denied, not run' : 'cancelled' }}</span>
                <span v-else-if="item.state === 'running'" class="ox-result">running</span>
              </p>
              <div v-if="item.ask?.state === 'pending'" class="ox-ask" :class="{ 'is-lit': lit(item.ask.at) }" @pointerenter="point(item.ask.at)" @pointerleave="release">
                <span class="ox-ask-text">The agent asks before it runs this. The run waits.</span>
                <span class="ox-ask-actions">
                  <button type="button" class="ox-allow" @click="answer('allow')">Allow</button>
                  <button type="button" class="ox-deny" @click="answer('deny')">Deny</button>
                </span>
              </div>
            </div>
          </template>
          <p v-if="turn.end" class="ox-end" :class="{ 'is-lit': lit(turn.end.at) }" @pointerenter="point(turn.end.at)" @pointerleave="release">
            <span class="ox-who">{{ turn.run }}</span>{{ turn.end.outcome }}
          </p>
        </div>
      </div>
      <div class="ox-send" role="group" aria-label="Send a message to the agent">
        <button v-for="item in list" :key="item.id" type="button" class="ox-chip" :disabled="!state.open || state.full" :title="item.prompt" @click="submit(item.id)">{{ item.label }}</button>
      </div>
      <p class="ox-hint">
        <span>{{ hint }}</span>
        <button v-if="state.active" type="button" class="ox-link" @click="cancel(state.active)">Cancel {{ state.active }}</button>
      </p>
    </div>

    <div ref="band" class="ox-wire" :class="{ 'is-dragging': dragging }" role="listbox" tabindex="0" aria-label="Envelopes that crossed the line, oldest first. Arrow keys step through them." :aria-activedescendant="shown ? `ox-mark-${shown.index}` : undefined" @keydown="keys" @pointerleave="release" @pointerdown="grab" @pointermove="slide" @pointerup="drop" @pointercancel="drop">
      <div class="ox-line"></div>
      <div class="ox-past"></div>
      <div class="ox-head"></div>
      <p class="ox-legend ox-legend-up" aria-hidden="true">the client sends</p>
      <p class="ox-legend ox-legend-down" aria-hidden="true">the agent sends</p>
      <div ref="tape" class="ox-tape" :style="{ transform: `translateX(${-offset}px)` }">
        <div
          v-for="mark in marks"
          :id="`ox-mark-${mark.index}`"
          :key="mark.index"
          role="option"
          class="ox-mark"
          :class="[`is-${mark.form}`, mark.outcome ? `is-${mark.outcome}` : '', { 'is-current': shown && shown.index === mark.index }]"
          :style="{ left: `${mark.x}px`, width: `${mark.width}px` }"
          :aria-selected="shown ? shown.index === mark.index : false"
          :aria-label="describe(mark)"
          @pointerenter="dragging || point(mark.index)"
          @click="pin(mark.index)"
        >
          <i></i>
          <b v-if="mark.sequence !== null">{{ mark.sequence }}</b>
          <em v-if="mark.outcome">{{ mark.run }} {{ mark.outcome }}</em>
        </div>
        <p v-if="shown" class="ox-flag" :class="shown.kind === 'request' ? 'is-up' : 'is-down'" :style="{ left: `${flag}px` }" aria-hidden="true">{{ shown.type }}</p>
      </div>
    </div>

    <div class="ox-lede">
      <p>OXAP is a draft, public-domain protocol. A client speaks it to oxap's own agent loop, or to Claude Code, Codex, Pi, OpenCode and other harnesses behind pinned adapters, and reads the same envelopes back.</p>
      <div class="ox-actions">
        <a class="ox-primary" :href="withBase('/start.html')">Start reading</a>
        <button type="button" class="ox-install" :aria-label="`Copy the install command: ${INSTALL}`" @click="copy">
          <code>{{ INSTALL }}</code><span>{{ copied ? 'Copied' : 'Copy' }}</span>
        </button>
      </div>
    </div>

    <div class="ox-crossed">
      <p v-if="shown" class="ox-crossed-head">
        <span>{{ shown.index + 1 }} of {{ marks.length }}</span><span>{{ origin(shown) }}</span>
        <button v-if="pinned !== null || panned" type="button" class="ox-link" @click="follow">Follow the run</button>
      </p>
      <p v-else class="ox-crossed-head"><span>Nothing has crossed yet.</span></p>
      <pre class="ox-json" tabindex="0" aria-label="The selected envelope as JSON"><code><span v-for="(row, line) in rows" :key="line" class="ox-row"><span v-for="(token, part) in row" :key="part" :class="`is-${token.kind}`">{{ token.text }}</span>{{ '\n' }}</span></code></pre>
      <p class="ox-caption">A scripted run in the real 0.2 wire format. Every answer you give goes back as an envelope.</p>
    </div>

    <p class="ox-sr" aria-live="polite">{{ announce }}</p>
  </section>
</template>

const PROFILE = 'oxap.agent-control-core'
const REVISION = 'cap-1'
const SESSION = 's1'
const CONTROL = 'control'
const AGENT = 'agent'
const CLIENT_TYPES = /\.request$/
const TERMINALS = new Set(['run.completed', 'run.failed', 'run.cancelled'])

export function scenarios(facts) {
  const decisions = facts.decisions
  const claude = facts.backends.find(backend => backend.type === 'claude')
  return [
    {
      id: 'count',
      label: 'Ask for a count',
      prompt: 'How many decisions are on record?',
      steps: [
        { say: 'I will count the records in decisions/. ' },
        {
          tool: 'Shell',
          args: { command: 'ls decisions/*.md | wc -l' },
          title: 'Run a shell command',
          work: 620,
          result: { exit_code: 0, stdout: `${decisions}\n` },
          granted: [{ say: `There are ${decisions} decision records. Two of them, 0001 and 0002, freeze the core semantics, and only a later decision can amend those.` }],
          denied: [{ say: 'Understood, I did not run it. The Decisions page of this site lists every record.' }]
        }
      ]
    },
    {
      id: 'haiku',
      label: 'Ask for a haiku',
      prompt: 'Write a haiku about rivers.',
      steps: [
        { think: 380 },
        { say: 'Mountain water runs,\none bed for every current.\nThe sea hears it once.', pace: 150 }
      ]
    },
    {
      id: 'pin',
      label: 'Ask about a pin',
      prompt: 'Which Claude Code version is pinned?',
      steps: [
        { say: 'The harness catalog holds the pin. ' },
        {
          tool: 'Read',
          args: { path: 'harnesses/claude-code.json' },
          title: 'Read a file',
          work: 420,
          result: { current: claude.pin },
          granted: [{ say: `Claude Code is pinned at ${claude.pin}. A pin moves by adding a version and a new corpus, never by editing one in place.` }],
          denied: [{ say: 'Understood, I did not read it. The pin is also in the backend table further down this page.' }]
        }
      ]
    }
  ]
}

function chunks(text) {
  return text.match(/\s*\S+\s*/g) ?? [text]
}

export function isTerminal(type) {
  return TERMINALS.has(type)
}

export function direction(type) {
  return CLIENT_TYPES.test(type) ? 'down' : 'up'
}

export class Wire {
  constructor({ list, wait, emit, change }) {
    this.list = list
    this.wait = wait
    this.emit = emit
    this.change = change
    this.log = []
    this.runs = new Map()
    this.order = []
    this.active = null
    this.queued = []
    this.counter = 0
    this.runCounter = 0
    this.open = false
    this.closed = false
  }

  close() {
    this.closed = true
    for (const run of this.runs.values()) this.pass(run, 'closed')
  }

  send(type, fields = {}, payload = {}) {
    if (this.closed) return null
    this.counter += 1
    const envelope = { protocol: 'oxap', version: '0.2', profile: PROFILE, id: `e${this.counter}`, type, ...fields, payload }
    const entry = {
      index: this.log.length,
      envelope,
      direction: direction(type),
      kind: CLIENT_TYPES.test(type) ? 'request' : type.endsWith('.response') ? 'response' : 'event',
      terminal: isTerminal(type),
      run: fields.run_id ?? null
    }
    this.log.push(entry)
    this.emit?.(entry)
    return envelope
  }

  event(run, type, payload = {}, fields = {}) {
    run.sequence += 1
    return this.send(type, { session_id: SESSION, run_id: run.id, sequence: run.sequence, capability_revision: REVISION, ...fields }, { session_id: SESSION, run_id: run.id, ...payload })
  }

  async connect() {
    const init = this.send('protocol.initialize.request', {}, { participant: { id: CONTROL, name: 'This page' }, profiles: [PROFILE], protocol_versions: ['0.2'] })
    await this.wait(140)
    this.send('protocol.initialize.response', { in_reply_to: init.id }, { endpoint: { id: AGENT, name: 'A scripted endpoint' }, profile: PROFILE, protocol_version: '0.2' })
    await this.wait(140)
    const caps = this.send('capabilities.request', {}, {})
    await this.wait(140)
    this.send('capabilities.response', { in_reply_to: caps.id, capability_revision: REVISION }, {
      endpoint: { id: AGENT, name: 'A scripted endpoint' },
      features: {
        'session.open': { level: 'native' },
        'session.message.submit': { level: 'native' },
        'session.message.delivery.auto': { level: 'native' },
        'session.message.delivery.queue': { level: 'native' },
        tools: { level: 'native' },
        permissions: { level: 'native' }
      },
      limits: { max_active_runs_per_session: 2, max_queued_runs_per_session: 1 }
    })
    await this.wait(140)
    const open = this.send('session.open.request', { session_id: SESSION, capability_revision: REVISION }, { session_id: SESSION })
    await this.wait(160)
    this.send('session.open.response', { in_reply_to: open.id, session_id: SESSION, capability_revision: REVISION }, { session_id: SESSION, status: 'idle' })
    this.open = true
  }

  canSubmit() {
    return this.open && !this.closed && this.queued.length === 0
  }

  submit(id) {
    if (!this.canSubmit()) return null
    const scenario = this.list.find(item => item.id === id)
    this.runCounter += 1
    const run = { id: `r${this.runCounter}`, scenario, sequence: 0, status: 'queued', text: '', messages: 0, calls: 0, cancel: false, gate: null, pending: null, prompt: scenario.prompt }
    this.runs.set(run.id, run)
    this.order.push(run.id)
    const request = this.send('session.message.submit.request', { session_id: SESSION, capability_revision: REVISION }, { session_id: SESSION, messages: [{ role: 'user', content: scenario.prompt }], delivery: 'auto' })
    const busy = this.active !== null
    const admitted = { session_id: SESSION, accepted: true, submission_id: `sub${this.runCounter}`, requested_delivery: 'auto', effective_delivery: busy ? 'queue' : 'start', admission: busy ? 'queued' : 'started', run_id: run.id, status: busy ? 'queued' : 'running' }
    if (busy) admitted.delivery_resolution = 'session_busy'
    this.send('session.message.submit.response', { in_reply_to: request.id, session_id: SESSION, capability_revision: REVISION }, admitted)
    if (busy) this.queued.push(run.id)
    else this.start(run)
    return run
  }

  start(run) {
    this.active = run.id
    run.status = 'running'
    run.done = this.play(run).then(() => this.settle(run))
  }

  settle(run) {
    if (this.closed) return
    if (this.active === run.id) this.active = null
    const next = this.queued.shift()
    if (next) this.start(this.runs.get(next))
    this.change?.()
  }

  async play(run) {
    await this.wait(120)
    if (this.closed) return
    if (run.cancel) {
      run.status = 'cancelled'
      this.event(run, 'run.cancelled', { reason: 'cancelled before it started' })
      return
    }
    run.started = true
    this.event(run, 'run.started', { status: 'running' })
    const completed = await this.steps(run, run.scenario.steps)
    if (this.closed) return
    if (!completed) {
      run.status = 'cancelled'
      this.event(run, 'run.cancelled', { reason: 'cancelled by the client' })
      return
    }
    await this.wait(160)
    if (run.cancel) {
      run.status = 'cancelled'
      this.event(run, 'run.cancelled', { reason: 'cancelled by the client' })
      return
    }
    run.status = 'completed'
    this.event(run, 'run.completed', { final_response: { role: 'assistant', content: run.text }, stop_reason: 'end_turn' })
  }

  async steps(run, list) {
    for (const step of list) {
      if (this.closed || run.cancel) return false
      if (step.think) {
        await this.wait(step.think)
      } else if (step.say) {
        if (!(await this.say(run, step))) return false
      } else if (step.tool) {
        if (!(await this.call(run, step))) return false
      }
    }
    return !this.closed && !run.cancel
  }

  async say(run, step) {
    run.messages += 1
    const message = `${run.id}-m${run.messages}`
    for (const text of chunks(step.say)) {
      await this.wait(step.pace ?? 58)
      if (this.closed || run.cancel) return false
      run.text += text
      this.event(run, 'content.delta', { message_id: message, part: { type: 'text', text } })
    }
    await this.wait(90)
    if (this.closed || run.cancel) return false
    this.event(run, 'content.completed', { message_id: message })
    return true
  }

  async call(run, step) {
    run.calls += 1
    const call = `${run.id}-t${run.calls}`
    const interaction = `${run.id}-p${run.calls}`
    const tool = { tool_call_id: call, execution_owner: AGENT, name: step.tool }
    await this.wait(260)
    if (this.closed || run.cancel) return false
    this.event(run, 'action.call.requested', { ...tool, requested_by: AGENT, arguments_json: step.args }, { tool_call_id: call })
    await this.wait(200)
    if (this.closed) return false
    if (run.cancel) {
      this.event(run, 'action.call.cancelled', tool, { tool_call_id: call })
      return false
    }
    const parties = { interaction_id: interaction, requested_by: AGENT, responded_by: CONTROL }
    run.pending = { interaction, call, step }
    this.event(run, 'action.permission.requested', { ...parties, tool_call_id: call, title: step.title, description: Object.values(step.args)[0], arguments_json: step.args, choices: [{ id: 'allow', label: 'Allow' }, { id: 'deny', label: 'Deny' }] }, { tool_call_id: call })
    const answer = await new Promise(resolve => { run.gate = resolve })
    if (this.closed) return false
    await this.wait(120)
    if (answer === 'cancelled') {
      this.event(run, 'action.permission.resolved', { ...parties, tool_call_id: call, outcome: 'cancelled' }, { tool_call_id: call })
      this.event(run, 'action.call.cancelled', tool, { tool_call_id: call })
      return false
    }
    const granted = answer === 'allow'
    this.event(run, 'action.permission.resolved', { ...parties, tool_call_id: call, outcome: 'resolved', granted, choice_id: answer }, { tool_call_id: call })
    await this.wait(140)
    if (!granted) {
      this.event(run, 'action.call.cancelled', tool, { tool_call_id: call })
      return this.steps(run, step.denied)
    }
    if (this.closed) return false
    if (run.cancel) {
      this.event(run, 'action.call.cancelled', tool, { tool_call_id: call })
      return false
    }
    this.event(run, 'action.call.started', tool, { tool_call_id: call })
    await this.wait(step.work)
    if (this.closed) return false
    if (run.cancel) {
      this.event(run, 'action.call.cancelled', tool, { tool_call_id: call })
      return false
    }
    this.event(run, 'action.call.completed', { ...tool, result: step.result }, { tool_call_id: call })
    return this.steps(run, step.granted)
  }

  pass(run, answer) {
    const gate = run.gate
    run.gate = null
    run.pending = null
    gate?.(answer)
  }

  waiting() {
    const run = this.active ? this.runs.get(this.active) : null
    return run?.pending ? { run, ...run.pending } : null
  }

  answer(choice) {
    const held = this.waiting()
    if (!held || !held.run.gate) return false
    const { run, interaction } = held
    const request = this.send('action.permission.resolve.request', { session_id: SESSION, run_id: run.id, capability_revision: REVISION }, { interaction_id: interaction, session_id: SESSION, run_id: run.id, requested_by: AGENT, responded_by: CONTROL, granted: choice === 'allow', choice_id: choice })
    this.send('action.permission.resolve.response', { in_reply_to: request.id, session_id: SESSION, run_id: run.id, capability_revision: REVISION }, { interaction_id: interaction, session_id: SESSION, run_id: run.id, accepted: true })
    this.pass(run, choice)
    return true
  }

  cancellable(id) {
    const run = this.runs.get(id)
    return Boolean(run) && !run.cancel && (run.status === 'running' || run.status === 'queued')
  }

  cancel(id) {
    if (!this.cancellable(id)) return false
    const run = this.runs.get(id)
    run.cancel = true
    const fields = { session_id: SESSION, run_id: run.id, capability_revision: REVISION }
    const request = this.send('run.cancel.request', fields, { session_id: SESSION, run_id: run.id })
    this.send('run.cancel.response', { ...fields, in_reply_to: request.id }, { session_id: SESSION, run_id: run.id, accepted: true, status: 'cancelling' })
    if (run.status === 'queued') {
      this.queued = this.queued.filter(queued => queued !== run.id)
      run.status = 'cancelled'
      this.event(run, 'run.cancelled', { reason: 'cancelled before promotion' })
      return true
    }
    run.status = 'cancelling'
    if (run.started) this.event(run, 'run.status.updated', { status: 'cancelling' })
    this.pass(run, 'cancelled')
    return true
  }
}

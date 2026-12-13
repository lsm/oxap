<script setup>
import { computed, ref } from 'vue'
import facts from '../../../.content/home.json'

const chosen = ref(null)
const active = computed(() => facts.rules.find(rule => rule.id === chosen.value) ?? null)
const trace = computed(() => active.value ?? facts.valid)
const source = computed(() => `https://github.com/lsm/oxap/blob/${facts.revision}/${trace.value.path}`)
const rows = computed(() => trace.value.envelopes.map((envelope, index) => ({
  id: envelope.id,
  type: envelope.type,
  sequence: envelope.sequence ?? null,
  up: !envelope.type.endsWith('.request'),
  bad: active.value !== null && active.value.at === index
})))
const text = computed(() => (active.value ? active.value.text.split('`') : []))
</script>

<template>
  <section class="ox-section ox-rules" aria-labelledby="ox-rules-title">
    <div class="ox-section-head">
      <h2 id="ox-rules-title">Break a rule and a validator names it.</h2>
      <p>The corpus holds {{ facts.fixtures.toLocaleString('en-US') }} fixtures, and {{ facts.rejected.toLocaleString('en-US') }} of them are wrong on purpose. Each one states the codes a validator must report. The cases below are taken from it as they are.</p>
    </div>
    <div class="ox-rules-body">
      <div class="ox-breaks" role="group" aria-label="Choose how to break the run">
        <button type="button" :aria-pressed="chosen === null" @click="chosen = null">Leave it valid</button>
        <button v-for="rule in facts.rules" :key="rule.id" type="button" :aria-pressed="chosen === rule.id" @click="chosen = rule.id">{{ rule.label }}</button>
      </div>
      <TransitionGroup tag="ol" name="ox-row" class="ox-trace" aria-label="The trace, in order">
        <li v-for="row in rows" :key="row.id" :class="{ 'is-up': row.up, 'is-bad': row.bad }">
          <i aria-hidden="true"></i>
          <code>{{ row.type }}</code>
          <span v-if="row.sequence !== null" class="ox-seq">sequence {{ row.sequence }}</span>
          <span class="ox-sr">{{ row.up ? 'from the agent' : 'from the client' }}</span>
        </li>
        <li v-if="active && active.at === null" key="ox-missing" class="is-bad is-missing">
          <i aria-hidden="true"></i>
          <span>The trace ends here. No terminal follows.</span>
        </li>
      </TransitionGroup>
      <div class="ox-verdict" :class="{ 'is-fail': active }" aria-live="polite">
        <p class="ox-stamp" :key="chosen ?? 'valid'">{{ active ? active.code : 'valid' }}</p>
        <p v-if="active" class="ox-rule">
          <template v-for="(part, index) in text" :key="index"><code v-if="index % 2">{{ part }}</code><template v-else>{{ part }}</template></template>
        </p>
        <p v-else class="ox-rule">A submit, its admission, a start and one terminal. There is nothing to report.</p>
        <p class="ox-source">
          <span v-if="active">Rule <code>{{ active.rule }}</code>. </span>
          <a :href="source" target="_blank" rel="noreferrer">{{ trace.path }}</a>
        </p>
      </div>
    </div>
  </section>
</template>

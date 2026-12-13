<script setup>
import { computed, onBeforeUnmount, ref } from 'vue'
import { withBase } from 'vitepress'
import facts from '../../../.content/home.json'

const chosen = ref(facts.backends[1].type)
const copied = ref(false)
let timer = null

const backend = computed(() => facts.backends.find(item => item.type === chosen.value))
const command = computed(() => {
  if (backend.value.type === 'oxap') return 'oxap run --model <provider>/<api>@<model> "say hi"'
  if (backend.value.bare) return `oxap run --backend ${backend.value.type} "say hi"`
  return `oxap serve --config ${backend.value.type}.json`
})
const note = computed(() => {
  if (backend.value.type === 'oxap') return `The built-in loop reaches any of the ${facts.providers} catalogued providers, or a custom endpoint.`
  if (backend.value.bare) return `oxap starts ${backend.value.name} itself and translates what it says. The adapter is pinned to ${backend.value.pin}.`
  return `A ${backend.value.type} entry in the service document names the executable to start.`
})

async function copy() {
  try {
    await navigator.clipboard.writeText(command.value)
    copied.value = true
    clearTimeout(timer)
    timer = setTimeout(() => { copied.value = false }, 1600)
  } catch {
    copied.value = false
  }
}

onBeforeUnmount(() => clearTimeout(timer))
</script>

<template>
  <section class="ox-section ox-swap" aria-labelledby="ox-swap-title">
    <div class="ox-section-head">
      <h2 id="ox-swap-title">Swap what runs it. The client reads the same envelopes.</h2>
      <p>Each adapter is pinned to the harness version its catalog entry names. Where a harness cannot do something, its capabilities say so: native, emulated, degraded or unavailable.</p>
    </div>
    <div class="ox-swap-body">
      <table class="ox-backends">
        <thead>
          <tr><th scope="col">Backend</th><th scope="col">What runs</th><th scope="col">Pinned at</th></tr>
        </thead>
        <tbody>
          <tr v-for="item in facts.backends" :key="item.type" :class="{ 'is-chosen': item.type === chosen }" @click="chosen = item.type">
            <th scope="row"><button type="button" :aria-pressed="item.type === chosen" @click.stop="chosen = item.type">{{ item.type }}</button></th>
            <td>{{ item.runs }}</td>
            <td><code v-if="item.pin">{{ item.pin }}</code><span v-else>its own code</span></td>
          </tr>
        </tbody>
      </table>
      <div class="ox-run">
        <button type="button" class="ox-command" :aria-label="`Copy the command: ${command}`" @click="copy">
          <code>{{ command }}</code><span>{{ copied ? 'Copied' : 'Copy' }}</span>
        </button>
        <p aria-live="polite">{{ note }} <a :href="withBase('/source/docs/choosing-a-backend.html')">What each backend needs</a></p>
      </div>
    </div>
  </section>
</template>

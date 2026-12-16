<!--
  A panel's own settings: a small button over its top right corner which opens a popover with the
  panel's controls (ViewSettings.vue in the `stack` layout) - its view and 3D mode, its edges and
  tag outlines, its pressure lines, flow arrows and flow lines, its vessels and its vectors - and
  a button which gives every panel what this one shows. The popover closes on Escape, on a click
  outside it and when the focus leaves it; it scrolls where the panel is short. Panels are small:
  the controls live here and not in a row of their own over every canvas. A viewer of one panel
  has no button: the tool bar is that panel's settings, and nothing of it is left over a picture.
-->
<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref } from 'vue'
import type { Mode3d } from '../gpu3d/renderer3d'
import ViewSettings from './ViewSettings.vue'
import type { SettingsOff, SettingsOffer, SettingsValue } from './view-settings'
import type { VesselColour, VesselStyle } from './vessels'
import type { View } from './view3d'

const props = defineProps<{
  /** The panel's variable, by name: the button and the popover say whose settings these are. */
  label: string
  offer: SettingsOffer
  value: SettingsValue
  off: SettingsOff
}>()

const emit = defineEmits<{
  view: [value: View]
  mode: [value: Mode3d]
  edges: [on: boolean]
  tag: [name: string, on: boolean]
  plines: [on: boolean]
  arrows: [on: boolean]
  flines: [on: boolean]
  vectors: [key: string]
  vstyle: [value: VesselStyle]
  vcolour: [value: VesselColour]
  /** Every panel takes what this one shows. */
  all: []
}>()

const open = ref(false)
const wrap = ref<HTMLElement>()
const button = ref<HTMLButtonElement>()
const panel = ref<HTMLElement>()

function onOutside(event: PointerEvent): void {
  if (wrap.value && !event.composedPath().includes(wrap.value)) close(false)
}

function close(refocus: boolean): void {
  if (!open.value) return
  open.value = false
  document.removeEventListener('pointerdown', onOutside, true)
  if (refocus) button.value?.focus()
}

async function toggle(): Promise<void> {
  if (open.value) {
    close(true)
    return
  }
  open.value = true
  document.addEventListener('pointerdown', onOutside, true)
  await nextTick()
  panel.value?.focus()
}

function onKeydown(event: KeyboardEvent): void {
  if (event.key !== 'Escape') return
  event.preventDefault()
  close(true)
}

/** The focus left the popover and its button (Tab, a click elsewhere): it closes. */
function onFocusout(event: FocusEvent): void {
  const next = event.relatedTarget as Node | null
  if (next && wrap.value?.contains(next)) return
  if (next) close(false)
}

onBeforeUnmount(() => {
  document.removeEventListener('pointerdown', onOutside, true)
})
</script>

<template>
  <span
    ref="wrap"
    class="panel-settings"
    :class="{ open }"
    @keydown="onKeydown"
    @focusout="onFocusout"
  >
    <button
      ref="button"
      type="button"
      class="button icon small settings-button"
      :aria-label="`Settings of ${props.label}`"
      :title="`The settings of ${props.label}: its view and what it draws over it`"
      aria-haspopup="dialog"
      :aria-expanded="open"
      @click="toggle"
    >
      <svg width="13" height="13" viewBox="0 0 16 16" aria-hidden="true">
        <path
          d="M2 4h5M11 4h3M2 8h8M14 8h0M2 12h3M9 12h5"
          fill="none"
          stroke="currentColor"
          stroke-width="1.4"
          stroke-linecap="round"
        />
        <circle cx="9" cy="4" r="1.9" />
        <circle cx="12" cy="8" r="1.9" />
        <circle cx="7" cy="12" r="1.9" />
      </svg>
    </button>
    <div
      v-if="open"
      ref="panel"
      class="popover"
      role="dialog"
      tabindex="-1"
      :aria-label="`Settings of ${props.label}`"
    >
      <div class="popover-head">
        <strong class="heading">{{ props.label }}</strong>
        <button
          type="button"
          class="button icon small close"
          aria-label="Close the settings"
          @click="close(true)"
        >
          <svg width="9" height="9" viewBox="0 0 8 8" aria-hidden="true">
            <path
              d="M1 1 L7 7 M7 1 L1 7"
              fill="none"
              stroke="currentColor"
              stroke-width="1.5"
              stroke-linecap="round"
            />
          </svg>
        </button>
      </div>
      <ViewSettings
        layout="stack"
        :offer="offer"
        :value="value"
        :off="off"
        :panel="props.label"
        @view="(v) => emit('view', v)"
        @mode="(v) => emit('mode', v)"
        @edges="(v) => emit('edges', v)"
        @tag="(name, on) => emit('tag', name, on)"
        @plines="(v) => emit('plines', v)"
        @arrows="(v) => emit('arrows', v)"
        @flines="(v) => emit('flines', v)"
        @vectors="(v) => emit('vectors', v)"
        @vstyle="(v) => emit('vstyle', v)"
        @vcolour="(v) => emit('vcolour', v)"
      />
      <button
        type="button"
        class="button small all"
        title="Every panel takes the settings of this one"
        @click="emit('all')"
      >
        Apply to all panels
      </button>
    </div>
  </span>
</template>

<style scoped>
/* over the panel's top right corner, beside the variable's label on the left */
.panel-settings {
  position: absolute;
  z-index: 6;
  top: 8px;
  right: 8px;
}

/*
 * The z-index above makes a stacking context of the button and its popover together, so the open
 * popover would be capped at 6 and a later panel's button, also 6, would be drawn over it. While
 * one is open its whole group rises above the buttons of the panels which follow.
 */
.panel-settings.open {
  z-index: 8;
}

.settings-button {
  width: 24px;
  height: 24px;
  background: color-mix(in srgb, var(--_bg-card) 88%, transparent);
}

.settings-button svg {
  fill: currentColor;
}

/* under the button, over the canvas; scrolls where the panel is short */
.popover {
  position: absolute;
  z-index: 7;
  top: calc(100% + 4px);
  right: 0;
  box-sizing: border-box;
  display: grid;
  gap: 10px;
  width: max-content;
  min-width: 190px;
  max-width: min(280px, 70vw);
  max-height: min(340px, 70vh);
  padding: 10px 12px 12px;
  overflow-y: auto;
  border: 1px solid var(--_line);
  border-radius: 8px;
  background: var(--_bg-card);
  box-shadow: var(--_shadow);
  text-align: left;
}

.popover:focus-visible {
  outline: 2px solid var(--_accent);
  outline-offset: -2px;
}

.popover-head {
  display: flex;
  gap: 8px;
  align-items: center;
  justify-content: space-between;
}

.heading {
  overflow: hidden;
  font-size: var(--_font-size);
  font-weight: 600;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.close {
  width: 20px;
  height: 20px;
  border: 0;
  background: none;
  color: var(--_fg-soft);
}

.close:hover {
  background: var(--_line);
  color: var(--_fg);
}

.all {
  justify-self: start;
}
</style>

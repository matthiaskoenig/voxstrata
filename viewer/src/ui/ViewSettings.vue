<!--
  The settings of a view: what a panel draws over its values, and in which view. One set of
  controls, used twice: in the toolbar in the `bar` layout, where it sets every panel at once
  (`value`'s fields are then the value every panel has, or undefined where they differ, which a
  check box shows as a mixed state and a list as `Mixed`), and in a panel's own popover
  (PanelSettings.vue) in the `stack` layout, where it sets that panel alone and offers the view
  (the 2D slice or the 3D view, and its mode) besides.

  The groups: the view (`views`); the lines over the picture (the edges, the outline of each tag,
  the pressure lines, the flow arrows and the flow lines of a perfusion); the vessel style, the
  trees as tubes, lines or none, by lumen or by tree (the trees shown and their opacity are the
  viewer's, in the toolbar); and the vectors. A control the view cannot take is disabled with the
  reason as its title (`off`).
-->
<script setup lang="ts">
import { computed } from 'vue'
import type { Mode3d } from '../gpu3d/renderer3d'
import { readable } from './format'
import type { SettingsOff, SettingsOffer, SettingsValue } from './view-settings'
import type { VesselColour, VesselStyle } from './vessels'
import { MODES_3D, type View } from './view3d'

const props = defineProps<{
  offer: SettingsOffer
  value: SettingsValue
  off: SettingsOff
  /** `bar`: a row of groups in the toolbar; `stack`: rows in a panel's popover. */
  layout: 'bar' | 'stack'
  /** Named in the labels of the controls (`of S`) where they are a panel's. */
  panel?: string | undefined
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
}>()

/** The modes of the 3D view, by name. */
const MODES: { value: Mode3d; label: string }[] = [
  { value: 'cutaway', label: 'Cutaway' },
  { value: 'iso', label: 'Iso-surfaces' },
  { value: 'volume', label: 'Volume' },
].filter((m): m is { value: Mode3d; label: string } => MODES_3D.includes(m.value as Mode3d))

const STYLES: Record<VesselStyle, string> = { tubes: 'Tubes', lines: 'Lines', off: 'Off' }

/** A control's name: a panel's says whose it is, for a screen reader. */
const named = (what: string) => (props.panel ? `${what} of ${props.panel}` : what)
/** A list shows `Mixed` where the panels differ: its value is then empty. */
const mixed = (value: string | undefined) => value === undefined
const listValue = (value: string | undefined) => value ?? ''
/** The reason a flow control cannot apply: no flow at all before one of its own. */
const arrowsOff = computed(() => props.off.flow ?? props.off.arrows)
const checked = (on: boolean | undefined) => on === true
/** A check box is mixed where the panels differ: neither on nor off. */
const indeterminate = (on: boolean | undefined) => on === undefined
</script>

<template>
  <div class="settings" :class="layout">
    <div v-if="offer.views" class="control control-view">
      <span class="label">View</span>
      <div class="view-row">
        <div
          class="views"
          role="radiogroup"
          :aria-label="named('View')"
          :class="{ mixed: value.view === undefined }"
          :title="value.view === undefined ? 'The panels show different views' : undefined"
        >
          <button
            type="button"
            role="radio"
            class="button segment"
            :aria-checked="value.view === '2d'"
            :aria-label="named('2D slice')"
            title="The slice, flat"
            @click="emit('view', '2d')"
          >
            2D
          </button>
          <button
            type="button"
            role="radio"
            class="button segment"
            :aria-checked="value.view === '3d'"
            :aria-label="named('3D view')"
            title="The result in 3D, cut by the slice's plane"
            @click="emit('view', '3d')"
          >
            3D
          </button>
        </div>
        <select
          name="panel-mode"
          class="input mode"
          :value="listValue(value.mode)"
          :aria-label="named('3D mode')"
          :disabled="!!off.mode"
          :title="off.mode ?? 'What the 3D view shows'"
          @change="emit('mode', ($event.target as HTMLSelectElement).value as Mode3d)"
        >
          <option v-if="mixed(value.mode)" value="" disabled>Mixed</option>
          <option v-for="m in MODES" :key="m.value" :value="m.value">{{ m.label }}</option>
        </select>
      </div>
    </div>
    <div class="control control-lines">
      <span class="label">Lines</span>
      <div class="checks">
        <label class="check" :title="off.edges">
          <input
            name="edges"
            type="checkbox"
            :checked="checked(value.edges)"
            :indeterminate="indeterminate(value.edges)"
            :disabled="!!off.edges"
            :aria-label="named('Edges')"
            @change="emit('edges', ($event.target as HTMLInputElement).checked)"
          />
          <span>Edges</span>
        </label>
        <label v-for="tag in offer.tags" :key="tag.name" class="check" :title="off.tags">
          <input
            :name="`line-${tag.name}`"
            type="checkbox"
            :checked="checked(value.tags[tag.name])"
            :indeterminate="indeterminate(value.tags[tag.name])"
            :disabled="!!off.tags"
            :aria-label="named(readable(tag.name))"
            @change="emit('tag', tag.name, ($event.target as HTMLInputElement).checked)"
          />
          <span class="swatch" :style="{ background: tag.colour }"></span>
          <span>{{ readable(tag.name) }}</span>
        </label>
        <label v-if="offer.pressure" class="check" :title="off.plines">
          <input
            name="pressure-lines"
            type="checkbox"
            :checked="checked(value.plines)"
            :indeterminate="indeterminate(value.plines)"
            :disabled="!!off.plines"
            :aria-label="named('Pressure lines')"
            @change="emit('plines', ($event.target as HTMLInputElement).checked)"
          />
          <span class="swatch swatch-pressure"></span>
          <span>Pressure lines</span>
        </label>
        <template v-if="offer.flow">
          <label class="check" :title="arrowsOff">
            <input
              name="flow-arrows"
              type="checkbox"
              :checked="checked(value.arrows)"
              :indeterminate="indeterminate(value.arrows)"
              :disabled="!!arrowsOff"
              :aria-label="named('Flow arrows')"
              @change="emit('arrows', ($event.target as HTMLInputElement).checked)"
            />
            <span>Flow arrows</span>
          </label>
          <label v-if="offer.flines" class="check" :title="off.flow">
            <input
              name="flow-lines"
              type="checkbox"
              :checked="checked(value.flines)"
              :indeterminate="indeterminate(value.flines)"
              :disabled="!!off.flow"
              :aria-label="named('Flow lines')"
              @change="emit('flines', ($event.target as HTMLInputElement).checked)"
            />
            <span>Flow lines</span>
          </label>
        </template>
      </div>
    </div>
    <!-- named for the style, not `Vessels`: the toolbar's opacity of that name is another. Its
         selects name themselves; the group has no name of its own, which would be theirs too -->
    <div v-if="offer.vesselStyles.length > 0" class="control control-vessel-look">
      <span class="label">Vessel style</span>
      <div class="checks look-row">
        <select
          name="vessel-style"
          class="input look"
          :value="listValue(value.vstyle)"
          :aria-label="named('Vessel style')"
          :disabled="!!off.vessels"
          :title="off.vessels ?? 'The vessels as tubes of their radii, as lines, or not at all'"
          @change="emit('vstyle', ($event.target as HTMLSelectElement).value as VesselStyle)"
        >
          <option v-if="mixed(value.vstyle)" value="" disabled>Mixed</option>
          <option v-for="style in offer.vesselStyles" :key="style" :value="style">
            {{ STYLES[style] }}
          </option>
        </select>
        <select
          v-if="offer.vesselColours"
          name="vessel-colour"
          class="input look"
          :value="listValue(value.vcolour)"
          :aria-label="named('Vessel colour')"
          :disabled="!!off.vessels || value.vstyle === 'off'"
          title="Coloured by their lumen concentration of the panel's variable, or by tree"
          @change="emit('vcolour', ($event.target as HTMLSelectElement).value as VesselColour)"
        >
          <option v-if="mixed(value.vcolour)" value="" disabled>Mixed</option>
          <option value="lumen">By lumen</option>
          <option value="tree">By tree</option>
        </select>
      </div>
    </div>
    <label v-if="offer.vectors.length > 0" class="control control-vectors">
      <span class="label">Vectors</span>
      <span class="checks">
        <select
          name="vectors"
          class="input vector-select"
          :value="listValue(value.vectors)"
          :aria-label="named('Vectors')"
          @change="emit('vectors', ($event.target as HTMLSelectElement).value)"
        >
          <option v-if="mixed(value.vectors)" value="" disabled>Mixed</option>
          <option value="">Off</option>
          <option v-for="layer in offer.vectors" :key="layer.key" :value="layer.key">
            {{ layer.label }}
          </option>
        </select>
      </span>
    </label>
  </div>
</template>

<style scoped>
.settings.bar {
  display: contents;
}

/* a panel's own settings: a row per group, the label over its controls */
.settings.stack {
  display: grid;
  gap: 10px;
}

.control {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.checks,
.view-row {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 12px;
  align-items: center;
  min-height: var(--_control-height);
}

.view-row {
  gap: 8px;
}

.check {
  display: inline-flex;
  gap: 5px;
  align-items: center;
  white-space: nowrap;
}

.check input {
  margin: 0;
}

/* a check box the view takes no part of (a voxel store's arrows in 3D) */
.check:has(input:disabled) {
  color: var(--_fg-soft);
}

.look-row {
  gap: 6px;
}

.look,
.mode {
  padding: 0 2px 0 6px;
}

.vector-select {
  max-width: 24ch;
  height: var(--_control-height);
}

/* a pressure line as the canvas draws it: white on a soft dark halo */
.swatch-pressure {
  background: #fff;
  box-shadow: 0 0 0 1px rgb(0 0 0 / 45%);
}

/* the 2D and 3D segments, as the slice bar draws them */
.views {
  display: inline-flex;
  flex: none;
}

.segment {
  padding: 0 10px;
  font-weight: 600;
}

.segment + .segment {
  margin-left: -1px;
}

.segment:first-child {
  border-top-right-radius: 0;
  border-bottom-right-radius: 0;
}

.segment:last-child {
  border-top-left-radius: 0;
  border-bottom-left-radius: 0;
}

.segment[aria-checked='true'] {
  position: relative;
  z-index: 1;
  border-color: var(--_accent);
  background: color-mix(in srgb, var(--_accent) 12%, var(--_bg-card));
  color: var(--_accent);
}

/* the panels differ: neither segment is the view, and the pair says so softly */
.views.mixed .segment {
  border-style: dashed;
}

/* the focus ring over the neighbours it overlaps */
.segment:focus-visible {
  position: relative;
  z-index: 2;
}

.stack .checks {
  flex-wrap: wrap;
  height: auto;
}

/* in a panel's popover the lines stack, one check box a row, so that the names read */
.stack .control-lines .checks {
  display: grid;
  gap: 4px;
}

.stack .control-lines .check {
  white-space: normal;
}

@container (max-width: 719px) {
  .bar .control-lines,
  .bar .control-vessel-look {
    grid-column: 1 / -1;
    order: 1;
  }
}
</style>

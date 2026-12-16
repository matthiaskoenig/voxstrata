// The legend of the flow arrows of the 2D and the 3D view (src/ui/flow-arrows.ts): its ticks, the
// constants of the length and the grid. Their state in the URL: flow-view.test.ts.
import { describe, expect, test } from 'vitest'
import { arrowScale } from '../src/flow/reference-speed'
import { arrowLegend, flowLegends, voxelFlowLegend, voxelFlowLegends } from '../src/ui/flow-arrows'

describe('the legend of the flow arrows', () => {
  test('its_ticks_are_0_a_tenth_of_the_reference_speed_and_at_least_it_on_the_log_scale', () => {
    const scale = arrowScale(13, 25)
    if (!scale) throw new Error('no scale')
    const legend = arrowLegend(scale, 'cut')
    // the colour on the length's log scale: 0, a tenth of the reference speed, it and faster (R20)
    expect(legend.ticks).toEqual([
      { at: 0, text: '0' },
      { at: Math.log(11) / Math.log(101), text: '1.30' },
      { at: 1, text: '≥ 13.0' },
    ])
    expect(legend.scale).toBe('a = 4.33 µm, v₀ = 0.130 µm/s')
    expect(legend.grid).toBe(
      'One every 25.0 µm on the cut: the length of the speed in its plane, the colour of the speed',
    )
    expect(arrowLegend(scale, 'volume').grid).toBe('One every 25.0 µm in the volume')
    // a wide spacing with all its whole digits: 10 240 µm, not 10 200
    const wide = arrowScale(13, 10240)
    if (!wide) throw new Error('no scale')
    expect(arrowLegend(wide, 'volume').grid).toBe('One every 10 240 µm in the volume')
  })
})

describe('the legend of the flow of a voxel store', () => {
  test('the_flow_lines_speed_range_is_log_from_its_low_end_to_its_top', () => {
    // the speed's range as the shell gives the engine: its top, down three decades
    const legend = voxelFlowLegend({ range: [3.66e-3, 3.66], lines: true, arrows: false })
    // the ends at the bar's ends (a slower or faster speed of their colour), the decade between
    // them in the middle of the log scale
    expect(legend.ticks).toEqual([
      { at: 0, text: '≤\u00a00.00366' },
      { at: 0.5, text: '0.116' },
      { at: 1, text: '≥\u00a03.66' },
    ])
    expect(legend.title).toBe('Flow lines')
    expect(legend.notes).toEqual(['Colour log of the speed'])
  })

  test('a_speed_range_from_0_has_no_middle_on_its_log_scale', () => {
    // no log of 0: the bar's ends alone, no 0 or NaN between them
    for (const lo of [0, -1]) {
      expect(voxelFlowLegend({ range: [lo, 10], lines: true, arrows: false }).ticks).toEqual([
        { at: 0, text: `≤\u00a0${lo === 0 ? '0.00' : '\u22121.00'}` },
        { at: 1, text: '≥\u00a010.0' },
      ])
    }
  })

  test('the_vectors_legend_marks_its_ends_as_the_lines_bar_s_does', () => {
    // a velocity chosen in Vectors: its colour clamped at both ends, as the Lines bar's flow of
    // the same velocity says it; a flux: hidden below its scale, its low end unmarked
    const velocity = { range: [0.0481, 48.1] as [number, number], lines: false, arrows: true }
    const lines = voxelFlowLegend(velocity).ticks.map((t) => t.text)
    const vectors = voxelFlowLegend({ ...velocity, label: 'Fluid velocity', units: 'um/s' })
    expect(vectors.ticks.map((t) => t.text)).toEqual(lines)
    expect(lines).toEqual(['≤\u00a00.0481', '1.52', '≥\u00a048.1'])
    const flux = voxelFlowLegend({ ...velocity, label: 'ged flux', units: 'mM um/s' })
    expect(flux.ticks.map((t) => t.text)).toEqual(['0.0481', '1.52', '≥\u00a048.1'])
    expect(flux.notes).toContain('Vectors below the scale are hidden.')
  })

  test('the_arrows_scale_is_their_spacing_and_their_length_by_the_speed_log', () => {
    const legend = voxelFlowLegend({ range: [0.01, 10], lines: true, arrows: true, spacing: 20 })
    expect(legend.title).toBe('Flow lines and arrows')
    expect(legend.ticks.map((t) => t.text)).toEqual(['≤\u00a00.0100', '0.316', '≥\u00a010.0'])
    // an arrow's length from a quarter of 0.9 of the spacing (the slowest) to 0.9 of it
    expect(legend.notes).toEqual([
      'Colour log of the speed',
      'Arrows one every 20.0\u00a0µm on the slice: their length from 4.50 to 18.0\u00a0µm, log of the ' +
        'speed in its plane',
    ])
    // the arrows alone, the spacing not known
    expect(voxelFlowLegend({ range: [0.01, 10], lines: false, arrows: true }).notes).toEqual([
      'Colour log of the speed',
      'Arrows on the slice: their length log of the speed in its plane',
    ])
    expect(voxelFlowLegend({ range: [0.01, 10], lines: false, arrows: true }).title).toBe(
      'Flow arrows',
    )
  })
})

describe('the legends of the perfusion of the panels', () => {
  const scale = arrowScale(13, 25)
  const label = (key: string) => `panel ${key}`

  test('one_for_the_panels_alike_the_lines_in_it', () => {
    const arrows = { scale, where: 'cut' as const }
    expect(
      flowLegends(
        200,
        [
          { key: 'S', arrows },
          { key: 'P', arrows: { ...arrows } },
        ],
        label,
      ),
    ).toEqual([{ key: 'all', lines: 200, arrows, panel: undefined }])
    // the lines alone, and nothing
    expect(flowLegends(50, [{ key: 'S', arrows: undefined }], label)).toEqual([
      { key: 'all', lines: 50, arrows: undefined, panel: undefined },
    ])
    expect(flowLegends(undefined, [{ key: 'S', arrows: undefined }], label)).toEqual([])
  })

  test('a_voxel_store_s_one_for_the_panels_alike_else_one_per_panel_named', () => {
    const flow = { range: [0.01, 10] as [number, number], lines: true, arrows: true, spacing: 80 }
    expect(
      voxelFlowLegends(
        250,
        [
          { key: 'S', flow },
          { key: 'P', flow: { ...flow } },
        ],
        label,
      ),
    ).toEqual([{ key: 'all', lines: 250, arrows: undefined, panel: undefined, voxel: flow }])
    const lines = { ...flow, arrows: false, spacing: undefined }
    expect(
      voxelFlowLegends(
        250,
        [
          { key: 'S', flow },
          { key: 'P', flow: undefined },
          { key: 'Q', flow: lines },
        ],
        label,
      ),
    ).toEqual([
      { key: 'S', lines: 250, arrows: undefined, panel: 'panel S', voxel: flow },
      { key: 'Q', lines: undefined, arrows: undefined, panel: 'panel Q', voxel: lines },
    ])
    expect(voxelFlowLegends(undefined, [{ key: 'S', flow: undefined }], label)).toEqual([])
  })

  test('one_per_panel_named_where_their_arrows_differ', () => {
    const near = { scale, where: 'cut' as const }
    const far = { scale: arrowScale(13, 50), where: 'cut' as const }
    expect(
      flowLegends(
        200,
        [
          { key: 'S', arrows: near },
          { key: 'P', arrows: undefined },
          { key: 'Q', arrows: far },
        ],
        label,
      ),
    ).toEqual([
      { key: 'S', lines: 200, arrows: near, panel: 'panel S' },
      { key: 'Q', lines: undefined, arrows: far, panel: 'panel Q' },
    ])
  })
})

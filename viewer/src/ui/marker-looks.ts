// Which markers of a voxel store's 3D view are behind what it shows (VoxelView.vue): a look asks
// the engine's pick at each marker's pixel in turn, and may be cut short when the points change.

/**
 * Whether each point of `keys` (`pinKey`) is behind what the view shows, by `look` (true: behind,
 * false: seen or nothing in front, undefined: not on the canvas) of each in turn, starting from
 * what `before` says. A look cut short once `stale` says so (the points changed) keeps what
 * `before` says of the points it did not reach, so that their markers keep their state until the
 * next look; a point not in `keys` goes.
 */
export async function lookBehind(
  keys: readonly string[],
  before: ReadonlyMap<string, boolean>,
  look: (k: number) => Promise<boolean | undefined>,
  stale: () => boolean,
): Promise<Map<string, boolean>> {
  const next = new Map<string, boolean>()
  for (const key of keys) {
    const was = before.get(key)
    if (was !== undefined) next.set(key, was)
  }
  for (const [k, key] of keys.entries()) {
    const behind = await look(k)
    if (stale()) break
    if (behind === undefined) next.delete(key)
    else next.set(key, behind)
  }
  return next
}

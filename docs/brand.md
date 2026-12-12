# Identity

voxstrata and its viewer share one visual language with the sbmlsim family: the refinement grid.
Every product has a mark drawn on the same field of 15 by 15 units, a lowercase wordmark in
JetBrains Mono, the same palette and the same app icon tile. The products differ in structure,
not in colour.

## Marks and lockups

### voxstrata

The mark refines a square field in three levels: one coarse cell of 7 units, level-1 cells of 3
units, and one corner refined into level-2 voxels of 1 unit. Every gap is 1 unit at every level.
The coarse cell is graphite, the level-1 cells slate, and the voxels, the finest scale, vermilion.

<div class="vx-grounds" markdown>
<figure class="vx-ground vx-ground--light">
  <img class="vx-lockup" src="../assets/brand/voxstrata/logo.svg" alt="The voxstrata lockup on a light ground">
  <span class="vx-marks">
    <img src="../assets/brand/voxstrata/mark.svg" alt="The voxstrata mark at 64 px" width="64" height="64">
    <img src="../assets/brand/voxstrata/mark.svg" alt="The voxstrata mark at 32 px" width="32" height="32">
    <img src="../assets/brand/voxstrata/apple-touch-icon.png" alt="The voxstrata app icon" width="60" height="60">
  </span>
</figure>
<figure class="vx-ground vx-ground--dark">
  <img class="vx-lockup" src="../assets/brand/voxstrata/logo-dark.svg" alt="The voxstrata lockup on a dark ground">
  <span class="vx-marks">
    <img src="../assets/brand/voxstrata/mark-dark.svg" alt="The voxstrata mark at 64 px, dark" width="64" height="64">
    <img src="../assets/brand/voxstrata/mark-dark.svg" alt="The voxstrata mark at 32 px, dark" width="32" height="32">
    <img src="../assets/brand/voxstrata/apple-touch-icon.png" alt="The voxstrata app icon" width="60" height="60">
  </span>
</figure>
</div>

### voxstrata viewer

The viewer keeps the grid and turns the coarse cell into a lens: a disc of 7 units, the only
vermilion element of its mark, while the voxels turn slate. In the lockup the word `viewer`
follows one word space after the name, in ink-muted.

<div class="vx-grounds" markdown>
<figure class="vx-ground vx-ground--light">
  <img class="vx-lockup" src="../assets/brand/voxstrata-viewer/logo.svg" alt="The voxstrata viewer lockup on a light ground">
  <span class="vx-marks">
    <img src="../assets/brand/voxstrata-viewer/mark.svg" alt="The viewer mark at 64 px" width="64" height="64">
    <img src="../assets/brand/voxstrata-viewer/mark.svg" alt="The viewer mark at 32 px" width="32" height="32">
    <img src="../assets/brand/voxstrata-viewer/apple-touch-icon.png" alt="The viewer app icon" width="60" height="60">
  </span>
</figure>
<figure class="vx-ground vx-ground--dark">
  <img class="vx-lockup" src="../assets/brand/voxstrata-viewer/logo-dark.svg" alt="The voxstrata viewer lockup on a dark ground">
  <span class="vx-marks">
    <img src="../assets/brand/voxstrata-viewer/mark-dark.svg" alt="The viewer mark at 64 px, dark" width="64" height="64">
    <img src="../assets/brand/voxstrata-viewer/mark-dark.svg" alt="The viewer mark at 32 px, dark" width="32" height="32">
    <img src="../assets/brand/voxstrata-viewer/apple-touch-icon.png" alt="The viewer app icon" width="60" height="60">
  </span>
</figure>
</div>

## Usage

- **Clear space.** Keep 4 field units, a quarter of the mark, free around a logo. The files
  include it.
- **Sizes.** The smallest mark is 16 px, the smallest lockup has a 20 px mark. The mark files are
  sharp at multiples of 32 px, where every cell edge falls on a whole pixel; at 16 px use
  `favicon.svg`, which is drawn on the pixel grid.
- **One vermilion element per mark.** In an interface vermilion is a signal: focus rings, link
  underlines, the current time point, the active probe and the selected voxel. On a light ground
  it never sets small text, and no text is set on it.
- **One colour.** Where colour is not available, use the `-mono` files, which draw every part in
  `currentColor`, or ink.
- **Grounds.** Use the light files on canvas and surface, the `-dark` files on the dark grounds.
  App icons and social cards sit on the tile colour only.
- **No changes.** Do not recolour, stretch, rotate or outline the marks, and do not add a second
  accent colour, gradients or shadows. Corners are square: 2 px on inputs and buttons, 4 px at most.

## Palette

Every colour has a light and a dark value. Text in ink and ink-muted holds at least 4.5:1 on
canvas and surface in both themes.

| Token | Light | Dark | Use |
| --- | --- | --- | --- |
| canvas | <span class="vx-swatch" style="--c: #f7f7f5"></span> `#f7f7f5` | <span class="vx-swatch" style="--c: #121416"></span> `#121416` | Page background |
| surface | <span class="vx-swatch" style="--c: #ffffff"></span> `#ffffff` | <span class="vx-swatch" style="--c: #1b1e21"></span> `#1b1e21` | Panels, cards and code blocks |
| rule | <span class="vx-swatch" style="--c: #d6d9dc"></span> `#d6d9dc` | <span class="vx-swatch" style="--c: #2e3338"></span> `#2e3338` | Hairline dividers |
| ink | <span class="vx-swatch" style="--c: #1d2024"></span> `#1d2024` | <span class="vx-swatch" style="--c: #eceef0"></span> `#eceef0` | Text, headings, the wordmark; voxel-0 of the marks |
| ink-muted | <span class="vx-swatch" style="--c: #4a5157"></span> `#4a5157` | <span class="vx-swatch" style="--c: #aab2b9"></span> `#aab2b9` | Secondary text, captions; voxel-1 of the marks |
| accent | <span class="vx-swatch" style="--c: #d2462a"></span> `#d2462a` | <span class="vx-swatch" style="--c: #e5553a"></span> `#e5553a` | Vermilion: the signal; voxel-2 of the marks |
| link | ink with an accent underline | <span class="vx-swatch" style="--c: #e5553a"></span> `#e5553a` | Link text |
| tile | <span class="vx-swatch" style="--c: #1d2024"></span> `#1d2024` | <span class="vx-swatch" style="--c: #1d2024"></span> `#1d2024` | App icons, social cards, the manifests' theme colour |

The names of the colours: graphite and frost (ink), slate and mist (ink-muted), vermilion and
ember (accent), paper and night (canvas).

## Type

| Role | Family | Set |
| --- | --- | --- |
| Wordmark, title of the home page | JetBrains Mono | Medium 500, 40/44 px, tracking -0.02 em |
| Headings | Public Sans | Semibold 600, 28/34 px and 20/28 px |
| Body text | Public Sans | Regular 400, 16/24 px, in ink |
| Captions | Public Sans | Regular 400, 14/20 px, in ink-muted |
| Code | JetBrains Mono | Regular 400, 14/20 px |
| Labels and numbers | JetBrains Mono | Medium 500, 12/16 px |

<div class="vx-specimen">
  <p class="vx-specimen__display">voxstrata</p>
  <p class="vx-specimen__heading">Hepatic clearance on a voxel grid</p>
  <p class="vx-specimen__body">Substances move by blood flow and diffusion through tissue phases.</p>
  <p class="vx-specimen__caption">Figure 2. Concentration at 30 min.</p>
  <p class="vx-specimen__code">voxstrata run lobule.toml</p>
  <p class="vx-specimen__label">t = 12.5 min</p>
</div>

Both families are under the SIL Open Font License 1.1. This site serves them itself, so it loads
nothing from a font service: [Public Sans](https://github.com/uswds/public-sans)
([license](assets/fonts/public-sans/OFL.txt)) and
[JetBrains Mono](https://github.com/JetBrains/JetBrainsMono)
([license](assets/fonts/jetbrains-mono/OFL.txt)). The wordmarks are JetBrains Mono Medium,
converted to outlines, so the logo files need no font.

## Files

| File | voxstrata | voxstrata viewer |
| --- | --- | --- |
| Lockup, light ground | [logo.svg](assets/brand/voxstrata/logo.svg) | [logo.svg](assets/brand/voxstrata-viewer/logo.svg) |
| Lockup, dark ground | [logo-dark.svg](assets/brand/voxstrata/logo-dark.svg) | [logo-dark.svg](assets/brand/voxstrata-viewer/logo-dark.svg) |
| Lockup, one colour | [logo-mono.svg](assets/brand/voxstrata/logo-mono.svg) | [logo-mono.svg](assets/brand/voxstrata-viewer/logo-mono.svg) |
| Mark, light ground | [mark.svg](assets/brand/voxstrata/mark.svg) | [mark.svg](assets/brand/voxstrata-viewer/mark.svg) |
| Mark, dark ground | [mark-dark.svg](assets/brand/voxstrata/mark-dark.svg) | [mark-dark.svg](assets/brand/voxstrata-viewer/mark-dark.svg) |
| Mark, one colour | [mark-mono.svg](assets/brand/voxstrata/mark-mono.svg) | [mark-mono.svg](assets/brand/voxstrata-viewer/mark-mono.svg) |
| Favicon, follows the colour scheme | [favicon.svg](assets/brand/voxstrata/favicon.svg) | [favicon.svg](assets/brand/voxstrata-viewer/favicon.svg) |
| Favicon, 16, 32 and 48 px | [favicon.ico](assets/brand/voxstrata/favicon.ico) | [favicon.ico](assets/brand/voxstrata-viewer/favicon.ico) |
| Favicon, PNG | [16 px](assets/brand/voxstrata/favicon-16x16.png), [32 px](assets/brand/voxstrata/favicon-32x32.png) | [16 px](assets/brand/voxstrata-viewer/favicon-16x16.png), [32 px](assets/brand/voxstrata-viewer/favicon-32x32.png) |
| Touch icon, 180 px | [apple-touch-icon.png](assets/brand/voxstrata/apple-touch-icon.png) | [apple-touch-icon.png](assets/brand/voxstrata-viewer/apple-touch-icon.png) |
| App icons, also maskable | [192 px](assets/brand/voxstrata/android-chrome-192x192.png), [512 px](assets/brand/voxstrata/android-chrome-512x512.png) | [192 px](assets/brand/voxstrata-viewer/android-chrome-192x192.png), [512 px](assets/brand/voxstrata-viewer/android-chrome-512x512.png) |
| Web manifest | [site.webmanifest](assets/brand/voxstrata/site.webmanifest) | [site.webmanifest](assets/brand/voxstrata-viewer/site.webmanifest) |

The [license note](assets/brand/LICENSE-NOTE.md) covers the wordmarks and the type. The marks are
original geometry and use no font or third-party artwork.

## The family

voxstrata refines a field in space, a quadtree; its sibling sbmlsim counts along rods in time,
an abacus. Within a family a variant changes one element and moves the vermilion to it.

- **[sbmlsim](https://github.com/matthiaskoenig/sbmlsim)** simulates SBML models and their
  experiments; its mark is an abacus of four rods whose vermilion open slots step like a time
  course.
- **[sbmlsim-core](https://github.com/matthiaskoenig/sbmlsim-core)** translates SBML models into
  C code and runs them; its abacus has three rods, the bottom one a die edge with eight vermilion
  pins.
- **sbmlsim-web**, sbmlsim in the browser; its abacus has three rods, the top one window chrome
  with three vermilion controls.

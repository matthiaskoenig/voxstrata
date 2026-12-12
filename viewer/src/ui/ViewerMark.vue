<!--
  The mark of the viewer (docs/brand.md, docs/assets/brand/voxstrata-viewer/mark.svg): the
  refinement grid whose coarse cell is a lens, the one vermilion element, the cells in slate. Its
  colours are the identity's, each a pair for the light and the dark scheme of the element. It is
  32 px, where every cell edge of its 16-unit field falls on a whole pixel. Decorative: the
  heading beside it names the viewer.
-->
<template>
  <svg class="mark" width="32" height="32" viewBox="0 0 16 16" aria-hidden="true" focusable="false">
    <path
      class="lens"
      d="M0.5 4 C0.5 2.06695 2.06695 0.5 4 0.5 C5.93305 0.5 7.5 2.06695 7.5 4 C7.5 5.93305 5.93305 7.5 4 7.5 C2.06695 7.5 0.5 5.93305 0.5 4 Z"
    />
    <path
      class="cells"
      d="M8.5 0.5 L11.5 0.5 L11.5 3.5 L8.5 3.5Z M8.5 4.5 L11.5 4.5 L11.5 7.5 L8.5 7.5Z M12.5 0.5 L15.5 0.5 L15.5 3.5 L12.5 3.5Z M12.5 4.5 L15.5 4.5 L15.5 7.5 L12.5 7.5Z M0.5 8.5 L3.5 8.5 L3.5 11.5 L0.5 11.5Z M0.5 12.5 L3.5 12.5 L3.5 15.5 L0.5 15.5Z M4.5 8.5 L7.5 8.5 L7.5 11.5 L4.5 11.5Z M4.5 12.5 L7.5 12.5 L7.5 15.5 L4.5 15.5Z M8.5 8.5 L11.5 8.5 L11.5 11.5 L8.5 11.5Z M12.5 8.5 L13.5 8.5 L13.5 9.5 L12.5 9.5Z M12.5 10.5 L13.5 10.5 L13.5 11.5 L12.5 11.5Z M14.5 8.5 L15.5 8.5 L15.5 9.5 L14.5 9.5Z M14.5 10.5 L15.5 10.5 L15.5 11.5 L14.5 11.5Z M8.5 12.5 L9.5 12.5 L9.5 13.5 L8.5 13.5Z M8.5 14.5 L9.5 14.5 L9.5 15.5 L8.5 15.5Z M10.5 12.5 L11.5 12.5 L11.5 13.5 L10.5 13.5Z M10.5 14.5 L11.5 14.5 L11.5 15.5 L10.5 15.5Z M12.5 12.5 L13.5 12.5 L13.5 13.5 L12.5 13.5Z M12.5 14.5 L13.5 14.5 L13.5 15.5 L12.5 15.5Z M14.5 12.5 L15.5 12.5 L15.5 13.5 L14.5 13.5Z M14.5 14.5 L15.5 14.5 L15.5 15.5 L14.5 15.5Z"
    />
  </svg>
</template>

<style scoped>
/* the field's left edge (half a unit, 1 px, inside the box) on the text's below it */
.mark {
  display: block;
  flex: none;
  margin-left: -1px;
}

.lens {
  fill: light-dark(#d2462a, #e5553a);
}

.cells {
  fill: light-dark(#4a5157, #aab2b9);
}
</style>

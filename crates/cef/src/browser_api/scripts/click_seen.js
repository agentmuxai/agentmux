function (last) {
  // After a click on the element (`this`): what reached its window since click_watch.js ran. `seen` counts events on
  // the element, `stray` events elsewhere (`hit` says where, in general words; `held` that they were stopped).
  // `seen` is `null` when no watch is running (the page was replaced). The watch ends once something was seen, or
  // when `last` says this is the final look.
  const win = this.ownerDocument.defaultView;
  const watch = win.__amxClickWatch;
  if (!watch) return { seen: null };
  const { seen, stray, held, hit } = watch;
  if (seen > 0 || stray > 0 || last) {
    watch.stop();
    delete win.__amxClickWatch;
  }
  return { seen, stray, held, hit };
}

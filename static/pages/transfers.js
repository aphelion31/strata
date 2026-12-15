// transfers page behaviour. Loaded deferred on transfers pages only, after app.js.
// Shortens long source and destination paths in the middle to fit their cell, keeping the start
// and the file name, as TransferLocationCell does. Runs again after every table swap.
(() => {
  const ellipsis = '…';
  const context = document.createElement('canvas').getContext('2d');
  const measure = (text) => context.measureText(text).width;

  function fit(element) {
    const label = element.querySelector('.location-visible');
    const value = element.dataset.full ?? '';
    if (!label) return;
    const width = element.clientWidth;
    context.font = getComputedStyle(element).font;
    if (measure(value) <= width) {
      label.textContent = value;
      return;
    }

    const characters = Array.from(value);
    const filename = value.slice(
      Math.max(value.lastIndexOf('/'), value.lastIndexOf('\\'), value.lastIndexOf(':')) + 1,
    );
    // Keep the whole file name when it fits, otherwise its ending.
    const suffixBudget =
      measure(ellipsis + filename) <= width
        ? width - measure(ellipsis)
        : Math.max(0, width * 0.8 - measure(ellipsis));

    let low = 0;
    let high = characters.length;
    while (low < high) {
      const middle = Math.ceil((low + high) / 2);
      if (measure(characters.slice(-middle).join('')) <= suffixBudget) low = middle;
      else high = middle - 1;
    }
    const suffixLength = Math.min(low, Array.from(filename).length || low);
    const suffix = suffixLength ? characters.slice(-suffixLength).join('') : '';

    low = 0;
    high = characters.length - suffixLength;
    while (low < high) {
      const middle = Math.ceil((low + high) / 2);
      if (measure(characters.slice(0, middle).join('') + ellipsis + suffix) <= width) low = middle;
      else high = middle - 1;
    }
    label.textContent = characters.slice(0, low).join('') + ellipsis + suffix;
  }

  const observer = new ResizeObserver((entries) => entries.forEach((entry) => fit(entry.target)));

  function watch() {
    observer.disconnect();
    document.querySelectorAll('[data-location]').forEach((element) => observer.observe(element));
  }

  document.body.addEventListener('htmx:afterSettle', watch);
  watch();
})();

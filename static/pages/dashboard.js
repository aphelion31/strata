// dashboard page behaviour. Loaded deferred on dashboard pages only, after app.js.
// The live cards poll every 3 s. A poll that would redraw an open "Needs attention" list waits,
// so the list does not close under the reader.
document.body.addEventListener('htmx:beforeRequest', (event) => {
  const live = document.getElementById('dashboard-live');
  if (event.detail.elt === live && live.querySelector('[data-popover][aria-hidden="false"]')) {
    event.preventDefault();
  }
});

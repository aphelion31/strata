// mounts page behaviour. Loaded deferred on mounts pages only, after app.js.
// After a save the page is reached with ?notice=...; the server puts the text in #mounts-notice.
const mountsNotice = document.getElementById('mounts-notice');
if (mountsNotice) {
  document.body.dispatchEvent(
    new CustomEvent('strataToast', { detail: { message: mountsNotice.dataset.message, variant: 'success' } }),
  );
}

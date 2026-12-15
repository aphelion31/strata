// serves page behaviour. Loaded deferred on serves pages only, after app.js.
// After a start the page is reached with ?notice=...; the server puts the text in #serves-notice.
const servesNotice = document.getElementById('serves-notice');
if (servesNotice) {
  document.body.dispatchEvent(
    new CustomEvent('strataToast', { detail: { message: servesNotice.dataset.message, variant: 'success' } }),
  );
}

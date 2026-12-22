// Purpose: Shared glue between HTMX responses and Basecoat components, for every page.
// Caller: base.html, loaded after htmx and Basecoat.
// Dependencies: htmx 2, Basecoat (toaster.toast).
// Main functions: toast and dialog events, backdrop close, 422 swaps.
// Side effects: Opens and removes dialogs.
// Page-specific behaviour (upload picker, explorer selection, ...) belongs in the page's own
// template as data attributes handled here, or in a small block below marked with the page name.

// Inkfolk portraits for remotes named by email (Google Drive accounts). Templates mark them with
// <span class="portrait" data-portrait="name">; the portrait is generated here, from the name, so nothing
// leaves the page. Without inkfolk.min.js the markers stay empty and the name shows alone.
const portraits = new Map();
function paintPortraits(root) {
  if (!window.inkfolk || !root.querySelectorAll) return;
  root.querySelectorAll('[data-portrait]:not([data-painted])').forEach((el) => {
    const seed = el.dataset.portrait.trim().toLowerCase().slice(0, 128);
    if (!seed) return;
    if (!portraits.has(seed)) portraits.set(seed, window.inkfolk.createAvatarDataUri({ style: 'folk', seed, size: 96, motion: false }));
    const img = document.createElement('img');
    img.alt = '';
    img.width = 20;
    img.height = 20;
    img.src = portraits.get(seed);
    el.replaceChildren(img);
    el.dataset.painted = '';
  });
}
document.addEventListener('DOMContentLoaded', () => paintPortraits(document));
document.body.addEventListener('htmx:load', (event) => paintPortraits(event.detail.elt));

const toast = (message, variant) =>
  document.getElementById('toasts')?.toast({ title: message, category: variant === 'error' ? 'error' : 'success' });

// Server events sent through the HX-Trigger header (see web::notify).
document.body.addEventListener('strataToast', (event) => toast(event.detail.message, event.detail.variant));
document.body.addEventListener('closeDialog', () =>
  document.querySelectorAll('dialog[open]').forEach((dialog) => dialog.close()));

// Validation errors answer 422 with the form to show again.
document.body.addEventListener('htmx:beforeSwap', (event) => {
  if (event.detail.xhr.status === 422) {
    event.detail.shouldSwap = true;
    event.detail.isError = false;
  }
});
document.body.addEventListener('htmx:responseError', () => toast('Request failed, please try again', 'error'));
document.body.addEventListener('htmx:sendError', () => toast('Could not reach the server', 'error'));

// A dialog swapped into #dialog-root opens itself and is removed once closed.
document.body.addEventListener('htmx:afterSwap', (event) =>
  event.detail.target.querySelectorAll('dialog[data-autoshow]').forEach((dialog) => dialog.showModal()));
document.addEventListener('close', (event) => {
  if (event.target.matches?.('dialog[data-autoshow]')) event.target.remove();
}, true);

document.addEventListener('htmx:historyRestore', () => window.basecoat?.initAll({ force: true }));

// A press that starts and ends on the backdrop closes a dialog. Alert dialogs wait for an answer.
let backdropPress = null;
document.addEventListener('pointerdown', (event) => {
  backdropPress = event.target.matches?.('dialog.dialog') ? event.target : null;
});

document.addEventListener('click', (event) => {
  const open = event.target.closest('[data-open-dialog]');
  if (open) document.getElementById(open.dataset.openDialog)?.showModal();

  const close = event.target.closest('[data-close-dialog]');
  if (close) close.closest('dialog')?.close();
  if (backdropPress && event.target === backdropPress) backdropPress.close();
  backdropPress = null;
});

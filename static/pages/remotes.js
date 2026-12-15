// remotes page behaviour. Loaded deferred on remotes pages only, after app.js.
// Rows open their remote on click (not when a link or button inside is clicked), and the
// toast left by a save (see remotes.rs redirect_to_list) is shown once on arrival.

document.addEventListener('click', (event) => {
  const row = event.target.closest('tr[data-href]');
  if (row && !event.target.closest('a, button')) window.location.href = row.dataset.href;
});

const notice = document.getElementById('remotes-notice');
if (notice) {
  document.body.dispatchEvent(new CustomEvent('strataToast', {
    detail: { message: notice.dataset.message, variant: 'success' },
  }));
}

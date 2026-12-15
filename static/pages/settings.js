// settings page behaviour. Loaded deferred on settings pages only, after app.js.
// Save and Reset stay disabled until a field differs from what rclone holds; the server checks again.

const isChanged = (field) => {
  if (field.tagName === 'SELECT') {
    const initial = field.querySelector('option[selected]') ?? field.options[0];
    return field.value !== initial?.value;
  }
  return field.value !== field.defaultValue;
};

const updateSettingsButtons = (form) => {
  const changed = Array.from(form.querySelectorAll('input, select, textarea'))
    .filter((field) => field.name)
    .some(isChanged);
  form.querySelectorAll('[data-settings-save], [data-settings-reset]').forEach((button) => {
    button.disabled = !changed;
  });
};

document.addEventListener('input', (event) => {
  const form = event.target.closest?.('#settings-form');
  if (form) updateSettingsButtons(form);
});
document.addEventListener('change', (event) => {
  const form = event.target.closest?.('#settings-form');
  if (form) updateSettingsButtons(form);
});
// Reset runs before the fields are restored, so the check waits a tick.
document.addEventListener('reset', (event) => {
  const form = event.target.closest?.('#settings-form');
  if (form) setTimeout(() => updateSettingsButtons(form));
});

// "Show config" lifts the blur over the config contents.
document.addEventListener('click', (event) => {
  const reveal = event.target.closest?.('[data-reveal-config]');
  if (reveal) reveal.closest('[data-config-reveal]')?.classList.add('is-revealed');

  // Copy the rclone version output, then confirm with the same toast the app uses.
  const copy = event.target.closest?.('[data-copy-version]');
  if (copy) {
    const text = document.getElementById('version-output')?.textContent ?? '';
    navigator.clipboard?.writeText(text);
    document.body.dispatchEvent(
      new CustomEvent('strataToast', { detail: { message: 'Copied to clipboard', variant: 'success' } }),
    );
  }
});

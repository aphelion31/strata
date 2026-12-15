// Purpose: Explorer behaviour the server cannot do alone: the transfer list (kept per tab),
//          prompts and confirms, upload and download, the sidebar filter and width.
// Caller: templates/base.html through the explore page (deferred, after htmx and app.js).
// Dependencies: htmx 2 (htmx.ajax, htmx events), app.js (strataToast event on body).
// Main functions: basket state, row actions, upload, download, sidebar.
// Side effects: Writes the transfer list to sessionStorage; sends the explorer's own requests.

(() => {
  const KEY = 'strata-explore-basket';
  const root = document.getElementById('explorer');
  if (!root) return;

  const base = root.dataset.base || '';
  const toast = (message, variant = 'success') =>
    htmx.trigger(document.body, 'strataToast', { message, variant });

  // ---- transfer list ----

  const load = () => {
    try {
      const items = JSON.parse(sessionStorage.getItem(KEY) || '[]');
      return Array.isArray(items) ? items : [];
    } catch {
      return [];
    }
  };
  let basket = load();
  const save = () => sessionStorage.setItem(KEY, JSON.stringify(basket));
  const sameItem = (a, b) => a.fs === b.fs && a.path === b.path;

  // The current folder's fs and path, as the server knows them.
  const tools = () => document.getElementById('explore-tools');
  const toolValues = () => (tools() ? Object.fromEntries(new FormData(tools())) : {});
  const query = () => document.getElementById('explore-q')?.value ?? '';

  function renderBasket() {
    const target = document.getElementById('explore-basket');
    const transferring = basket.length > 0;
    root.dataset.transferring = transferring ? 'true' : 'false';
    const upload = root.querySelector('[data-upload]');
    if (upload) upload.disabled = transferring;
    if (!target) return;
    if (!transferring) {
      target.innerHTML = '';
      applyRows();
      return;
    }
    htmx.ajax('POST', `${base}/explore/basket`, {
      target,
      swap: 'innerHTML',
      values: { ...toolValues(), items: JSON.stringify(basket) },
    });
    applyRows();
  }

  // Marks each row that is in the list, and changes the Add button to Remove.
  function applyRows() {
    root.querySelectorAll('#explore-list tr[data-path]').forEach((row) => {
      const item = { fs: root.dataset.fs, path: row.dataset.path };
      const on = basket.some((b) => sameItem(b, item));
      if (on) row.dataset.state = 'selected';
      else delete row.dataset.state;
    });
  }

  function setBasket(items) {
    basket = items;
    save();
    renderBasket();
  }

  function rowItem(row) {
    return {
      fs: root.dataset.fs,
      path: row.dataset.path,
      name: row.dataset.name,
      isDir: row.dataset.folder === 'true',
    };
  }

  // ---- actions on rows and the folder ----

  // Sends an action for the folder on screen, with the row's name and kind when it has one.
  function send(url, row, extra = {}) {
    const values = { ...toolValues(), q: query(), ...extra };
    if (row) {
      values.name = row.dataset.name;
      values.folder = row.dataset.folder;
    }
    htmx.ajax('POST', url, { values, target: '#explore-list', swap: 'outerHTML' });
  }

  document.addEventListener('click', (event) => {
    const button = event.target.closest('button');
    if (!button || button.disabled) return;
    const row = button.closest('tr[data-path]');

    if (button.matches('[data-upload]')) {
      document.getElementById('upload-input')?.click();
      return;
    }
    if (button.matches('[data-basket-add]') && row) {
      setBasket([rowItem(row)]);
      return;
    }
    if (button.matches('[data-basket-toggle]') && row) {
      const item = rowItem(row);
      setBasket(basket.some((b) => sameItem(b, item))
        ? basket.filter((b) => !sameItem(b, item))
        : [...basket, item]);
      return;
    }
    if (button.matches('[data-basket-remove]')) {
      const [fs, path] = JSON.parse(button.dataset.basketRemove);
      setBasket(basket.filter((b) => !sameItem(b, { fs, path })));
      return;
    }
    if (button.matches('[data-basket-cancel]')) {
      setBasket([]);
      toast('Transfer cancelled.');
      return;
    }
    if (button.matches('[data-download]') && row) {
      download(rowItem(row));
      return;
    }
    if (button.matches('[data-prompt]')) {
      // window.prompt, as the original asks for names. A blank answer does nothing.
      const answer = window.prompt(button.dataset.prompt, button.dataset.default || '');
      if (answer === null || !answer.trim()) return;
      send(button.dataset.action, row, { [button.dataset.field || 'new_name']: answer.trim() });
      return;
    }
    if (button.matches('[data-confirm]')) {
      if (!window.confirm(button.dataset.confirm)) return;
      send(button.dataset.action, row);
      return;
    }
    if (button.matches('[data-sidebar-toggle]')) {
      document.getElementById('explorer-side')?.classList.toggle('is-compact');
    }
  });

  // The transfer card's answer: failed items stay in the list, with the error they had.
  document.body.addEventListener('strataBasket', (event) => {
    const { items = [], error = '' } = event.detail || {};
    setBasket(items.map(({ fs, path, name, isDir }) => ({ fs, path, name, isDir })));
    if (error) toast(error, 'error');
  });

  // ---- upload: one file after the other, as the original ----

  const input = document.getElementById('upload-input');
  const uploadButton = root.querySelector('[data-upload]');
  input?.addEventListener('change', async () => {
    const files = Array.from(input.files || []);
    input.value = '';
    if (!files.length) return;
    const label = uploadButton?.querySelector('[data-label]');
    if (uploadButton) uploadButton.disabled = true;
    if (label) label.textContent = 'Uploading…';
    const { fs, path } = toolValues();
    try {
      for (const file of files) {
        const body = new FormData();
        body.append('file', file, file.name);
        const res = await fetch(`${base}/explore/upload?${new URLSearchParams({ fs, path })}`, {
          method: 'POST',
          body,
        });
        if (!res.ok) {
          const text = await res.text();
          toast(`Failed to upload ${file.name}: ${text || `${res.status} ${res.statusText}`}`, 'error');
          return;
        }
      }
      toast('Upload complete.');
    } catch {
      toast('Upload failed', 'error');
    } finally {
      if (label) label.textContent = 'Upload';
      renderBasket();
      htmx.ajax('GET', `${base}/explore/list`, {
        values: { ...toolValues(), q: query() },
        target: '#explore-list',
        swap: 'outerHTML',
      });
    }
  });

  // ---- download: fetched and saved as a blob, as the original; folders come as ZIP ----

  async function download(item) {
    const params = new URLSearchParams({
      fs: item.fs,
      path: item.path,
      folder: String(item.isDir),
    });
    try {
      const res = await fetch(`${base}/explore/download?${params}`);
      if (!res.ok) {
        const text = await res.text();
        toast(`Download failed: ${text || `${res.status} ${res.statusText}`}`, 'error');
        return;
      }
      const blob = await res.blob();
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = item.isDir ? `${item.name}.zip` : item.name;
      document.body.appendChild(a);
      a.click();
      a.remove();
      URL.revokeObjectURL(url);
    } catch {
      toast('Download failed', 'error');
    }
  }

  // ---- sidebar: filter by name, and the width handle ----

  document.getElementById('side-search')?.addEventListener('input', (event) => {
    const needle = event.target.value.trim().toLowerCase();
    document.querySelectorAll('#explorer-side [data-group]').forEach((group) => {
      let visible = 0;
      group.querySelectorAll('[data-filter]').forEach((link) => {
        const show = !needle || link.dataset.filter.toLowerCase().includes(needle);
        link.hidden = !show;
        if (show) visible += 1;
      });
      group.hidden = needle !== '' && visible === 0;
    });
  });

  // The list is replaced by htmx: its rows keep the transfer marks.
  document.body.addEventListener('htmx:afterSettle', () => {
    if (document.getElementById('explore-list')) applyRows();
  });

  renderBasket();
})();

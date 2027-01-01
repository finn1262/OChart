const root = document.getElementById('app');
if (!root) throw new Error('Missing #app root');
if (typeof window.ochart !== 'object') throw new Error('Missing O-Chart bridge');

root.innerHTML = `
  <header class="ochart-topbar"><span class="ochart-brand">O-Chart</span></header>
  <main class="ochart-main"><div class="ochart-placeholder">Loading workspace…</div></main>
  <footer class="ochart-status">${window.ochart.platform} · v${window.ochart.version}</footer>
`;
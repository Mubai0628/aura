// Runs before the interface's own scripts and apart from them. When those cannot be loaded, or
// stop before anything is drawn, the startup screen says so and offers to load the page again;
// once something is drawn, the interface explains its own failures (src/PageFailure.tsx).
(() => {
  const SETTLE_MS = 1500;
  const GIVE_UP_MS = 30_000;
  const drawn = () => (document.getElementById('root')?.childElementCount ?? 0) > 0;

  const say = (reason) => {
    const splash = document.getElementById('aura-splash');
    const caption = document.getElementById('aura-splash-caption');
    if (!splash || !caption || drawn() || splash.dataset.failed === 'true') return;
    splash.dataset.failed = 'true';
    splash.removeAttribute('aria-hidden');
    caption.setAttribute('role', 'alert');
    caption.textContent = `${reason}，正在运行的任务不受影响；重新载入后仍然如此，请重启 Aura`;
    const again = document.createElement('button');
    again.type = 'button';
    again.textContent = '重新载入';
    again.addEventListener('click', () => location.reload());
    splash.append(again);
    again.focus();
  };

  addEventListener(
    'error',
    (event) => {
      if (event.target instanceof HTMLScriptElement) say('界面文件没有加载成功');
      // An error that stopped nothing leaves the interface drawn a moment later.
      else if (event.target === window) window.setTimeout(say, SETTLE_MS, '界面启动时出错');
    },
    true,
  );
  window.setTimeout(say, GIVE_UP_MS, '界面一直没有加载出来');
})();

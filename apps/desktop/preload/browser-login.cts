// This sandboxed preload has no public bridge. It serves the top-level document only.
import { ipcRenderer } from 'electron';
const channel = 'aura:private:v1:browser-login';
const message = 'aura:private:v1:browser-form';
const sensitive =
  'input[type="password" i],input[autocomplete*="one-time-code" i],input[autocomplete*="cc-" i],iframe[title*="captcha" i]';

function displayed(input: HTMLInputElement) {
  return (
    !input.disabled &&
    !input.readOnly &&
    input.getClientRects().length > 0 &&
    getComputedStyle(input).visibility === 'visible'
  );
}
function loginForm() {
  if (
    location.protocol !== 'https:' ||
    new URL(location.href).username ||
    new URL(location.href).password
  )
    return;
  const credentials = document.querySelectorAll(sensitive);
  if (credentials.length !== 1) return;
  const password = credentials.item(0);
  if (
    !(password instanceof HTMLInputElement) ||
    password.type !== 'password' ||
    !displayed(password)
  )
    return;
  if (password.autocomplete && password.autocomplete !== 'current-password') return;
  const form = password.form;
  if (
    !form ||
    form.method !== 'post' ||
    form.autocomplete === 'off' ||
    (form.target && form.target !== '_self')
  )
    return;
  const destination = new URL(form.action, location.href);
  if (destination.origin !== location.origin || destination.username || destination.password)
    return;
  if (
    /(?:payment|checkout|credit|one.time|otp|cvc|cvv|pin|passcode|验证码|支付|密码重置)/iu.test(
      [
        form.id,
        form.getAttribute('name'),
        password.name,
        password.id,
        password.placeholder,
        destination.pathname,
      ].join(' '),
    )
  )
    return;
  const accounts = Array.from(form.elements).filter(
    (input): input is HTMLInputElement =>
      input instanceof HTMLInputElement &&
      ['text', 'email', 'tel'].includes(input.type) &&
      displayed(input) &&
      (input.autocomplete === 'username' ||
        input.autocomplete === 'email' ||
        (!input.autocomplete &&
          /^(?:email|account|phone|user|username|login)$/iu.test(input.name))),
  );
  if (accounts.length !== 1) return;
  return { form, username: accounts[0]!, password, action: destination.href };
}

function wire() {
  let selected: ReturnType<typeof loginForm>;
  let grant = '';
  const report = () => {
    const blocked = document.querySelector(sensitive) !== null;
    if (last === blocked) return;
    last = blocked;
    ipcRenderer.send(channel, { kind: 'protected', blocked });
  };
  let last: boolean | undefined;
  window.addEventListener(
    'DOMContentLoaded',
    () => {
      report();
      let timer = 0;
      new MutationObserver(() => {
        if (!timer)
          timer = window.setTimeout(() => {
            timer = 0;
            report();
          }, 100);
      }).observe(document.documentElement, {
        subtree: true,
        childList: true,
        attributeFilter: ['type', 'autocomplete'],
      });
    },
    { once: true },
  );
  window.addEventListener('pagehide', () => {
    grant = '';
    selected = undefined;
  });
  ipcRenderer.on(
    message,
    (
      _event,
      info: {
        kind: string;
        id: string;
        origin: string;
        grant: string;
        username?: string;
        password?: string;
      },
    ) => {
      if (info.origin !== location.origin) return;
      const current = loginForm();
      const reply = (ok: boolean) =>
        ipcRenderer.send(channel, { kind: 'response', id: info.id, ok });
      if (info.kind === 'probe') {
        selected = current;
        grant = info.grant;
        reply(!!current);
        return;
      }
      const same =
        current &&
        selected &&
        selected.form === current.form &&
        selected.username === current.username &&
        selected.password === current.password &&
        selected.action === current.action &&
        grant === info.grant;
      selected = undefined;
      grant = '';
      if (!same || !current || info.kind !== 'fill' || !info.username || !info.password)
        return reply(false);
      // Never use script in the page's world. Set both values before dispatching any site event.
      current.username.value = info.username;
      current.password.value = info.password;
      for (const field of [current.username, current.password]) {
        field.dispatchEvent(new Event('input', { bubbles: true }));
        field.dispatchEvent(new Event('change', { bubbles: true }));
      }
      reply(true);
    },
  );
  window.addEventListener(
    'submit',
    (event) => {
      if (!event.isTrusted || !navigator.userActivation.isActive || event.defaultPrevented) return;
      const current = loginForm();
      if (
        !current ||
        event.target !== current.form ||
        !current.password.value ||
        !current.username.value
      )
        return;
      if (
        event.submitter &&
        ['formaction', 'formmethod', 'formtarget'].some((field) =>
          event.submitter!.hasAttribute(field),
        )
      )
        return;
      ipcRenderer.send(channel, {
        kind: 'login',
        username: current.username.value,
        password: current.password.value,
        action: current.action,
      });
    },
    true,
  );
}
if (process.isMainFrame && window === window.top && location.protocol === 'https:') wire();

function watchPosition() {
  const stateChannel = 'aura:private:v1:browser-position';
  let manual = false;
  let timer = 0;
  let timeout = 0;
  const cancel = () => {
    manual = true;
    window.clearTimeout(timeout);
  };
  for (const type of [
    'wheel',
    'touchstart',
    'pointerdown',
    'keydown',
    'hashchange',
    'popstate',
    'pagehide',
  ])
    window.addEventListener(
      type,
      (event) => {
        if (event.isTrusted) cancel();
      },
      { capture: true, passive: true },
    );
  const publish = () => {
    timer = 0;
    ipcRenderer.send(stateChannel, Math.round(window.scrollX), Math.round(window.scrollY));
  };
  window.addEventListener(
    'scroll',
    () => {
      if (!timer) timer = window.setTimeout(publish, 240);
    },
    { passive: true },
  );
  window.addEventListener('pagehide', () => window.clearTimeout(timer));
  ipcRenderer.on(stateChannel, (_event, request: { url: string; x: number; y: number }) => {
    const until = performance.now() + 1400;
    const restore = () => {
      if (
        manual ||
        location.href !== request.url ||
        window.scrollX ||
        window.scrollY ||
        performance.now() > until
      )
        return;
      const el = document.scrollingElement;
      if (
        el &&
        el.scrollHeight - el.clientHeight >= request.y &&
        el.scrollWidth - el.clientWidth >= request.x
      ) {
        window.scrollTo({ top: request.y, left: request.x, behavior: 'instant' });
        manual = true;
      } else timeout = window.setTimeout(restore, 80);
    };
    restore();
  });
}
if (
  process.isMainFrame &&
  window === window.top &&
  ['https:', 'http:', 'file:'].includes(location.protocol)
)
  watchPosition();

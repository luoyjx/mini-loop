'use strict';

// Served only by the Router, never included in the offline shell. The fragment
// is removed before rendering and never used as a query string or cookie.
const phoneRouter = (() => {
  const tokenKey = 'proactive:router:token:v1';
  const uuid = () => crypto.randomUUID();
  const networkError = 'Couldn’t confirm the update. Check your connection and try again.';
  let fragment;
  if (typeof location !== 'undefined' && location.pathname === '/connected/phone.html') {
    fragment = new URLSearchParams(location.hash.slice(1)).get('token');
    if (location.hash || location.search) history.replaceState(null, '', location.pathname);
  }

  function tabStorage(scope) {
    const prefix = 'proactive:router:v1:' + encodeURIComponent(scope) + ':';
    return {
      getItem(key) { try { return sessionStorage.getItem(prefix + key); } catch { return null; } },
      setItem(key, value) { sessionStorage.setItem(prefix + key, value); },
      removeItem(key) { sessionStorage.removeItem(prefix + key); }
    };
  }

  // This disclosure contains only the Router's public receipt fields. A
  // stale receipt or local path must not get attached to another chat.
  function validReceipt(bot, message, index) {
    const receipt = message.receipt;
    if (receipt == null) return true;
    const hash = value => typeof value === 'string' && /^[0-9a-f]{64}$/i.test(value);
    const source = receipt.source;
    return message.role === 'bot' && bot.id === receipt.botID &&
      typeof receipt.jobID === 'string' && /^[\w-]{1,128}$/.test(receipt.jobID) &&
      bot.controls.some(item => item.messageID === index && item.id === receipt.jobID) &&
      Number.isSafeInteger(receipt.attempt) && receipt.attempt > 0 && Number.isFinite(receipt.completedAt) &&
      hash(receipt.inputs) && hash(receipt.result) && (!source || (
        typeof source.id === 'string' && /^[a-z0-9_-]{1,64}$/i.test(source.id) &&
        hash(source.version) && Number.isFinite(source.updatedAt)));
  }

  function snapshot(data, workspaceID) {
    if (!data || typeof data.workspaceID !== 'string' || !data.workspaceID ||
        !Number.isSafeInteger(data.revision) || !Array.isArray(data.bots) || !data.bots.length ||
        !Array.isArray(data.sources) || !data.sources.every(id => typeof id === 'string')) {
      throw new Error('Router returned an invalid workspace.');
    }
    if (workspaceID && data.workspaceID !== workspaceID) {
      throw new Error('The Router workspace changed. Disconnect and sign in again.');
    }
    const ids = new Set();
    for (const bot of data.bots) {
      if (!bot || typeof bot.id !== 'string' || !bot.id || ids.has(bot.id) || typeof bot.name !== 'string' ||
          !Array.isArray(bot.messages) || !bot.messages.every(m => m && ['bot','user'].includes(m.role) &&
            typeof m.text === 'string' && Number.isFinite(m.at)) ||
          !Array.isArray(bot.followUps) || !Array.isArray(bot.controls) ||
          ![...bot.followUps, ...bot.controls].every(item => item && Number.isSafeInteger(item.version) &&
            Number.isSafeInteger(item.messageID) && bot.messages[item.messageID]?.role === 'bot') ||
          !bot.followUps.every(item => item.botID === bot.id && Number.isSafeInteger(item.id)) ||
          !bot.controls.every(item => typeof item.id === 'string' && typeof item.label === 'string' &&
            Array.isArray(item.actions) && item.actions.every(a => typeof a.key === 'string' && typeof a.label === 'string')) ||
          !bot.messages.every((message, index) => validReceipt(bot, message, index))) {
        throw new Error('Router returned an invalid chat.');
      }
      ids.add(bot.id);
      bot.draft = '';
    }
    return data;
  }

  async function request(token, path, command) {
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), 12000);
    try {
      const response = await fetch(path, {
        method:command ? 'POST' : 'GET', signal:controller.signal,
        cache:'no-store', credentials:'omit', redirect:'error', mode:'same-origin', referrerPolicy:'same-origin',
        headers:{Authorization:'Bearer ' + token, ...(command ? {'Content-Type':'application/json'} : {})},
        body:command ? JSON.stringify(command) : undefined
      });
      if (response.status === 204 && !command) return null;
      const json = await response.json().catch(() => null);
      if (response.status !== 200) {
        const message = response.status === 401 ? 'Check your Router access token and reconnect.'
          : typeof json?.error === 'string' ? json.error : networkError;
        throw Object.assign(new Error(message), {status:response.status});
      }
      if (!json) throw new Error(networkError);
      return json;
    } finally { clearTimeout(timeout); }
  }

  // A draft has its own UUID. Use it as the request ID across uncertain sends
  // and reloads. Other pending operations only need a compact tab-local receipt.
  function commands(workspaceID, storage, execute) {
    const pending = new Map();
    return async (command, draftID) => {
      const key = 'pending:' + JSON.stringify([command.type, command.botID, command.id]);
      let receipt;
      if (command.type === 'send') {
        if (typeof draftID !== 'string' || !draftID) throw new Error('Edit the draft and try again.');
        receipt = {requestID:draftID};
      } else {
        const signature = JSON.stringify(command);
        try { receipt = pending.get(key) ?? JSON.parse(storage.getItem(key)); } catch { /* Ignore broken hints. */ }
        if (receipt?.signature !== signature) {
          receipt = {signature, requestID:uuid()};
          pending.set(key, receipt);
          try { storage.setItem(key, JSON.stringify(receipt)); } catch { /* Retain in memory. */ }
        }
      }
      const result = snapshot(await execute({...command, workspaceID, requestID:receipt.requestID}), workspaceID);
      if (command.type !== 'send') {
        pending.delete(key);
        try { storage.removeItem(key); } catch { /* The server also deduplicates retries. */ }
      }
      return result;
    };
  }

  function disconnect() {
    try { sessionStorage.removeItem(tokenKey); } catch { /* Session was memory-only. */ }
    location.reload();
  }

  function connection(token, initial) {
    const {workspaceID} = initial;
    const storage = tabStorage(workspaceID);
    const post = commands(workspaceID, storage, data => request(token, '/v1/commands', data));
    let timer, refreshing = false;
    function listen(currentRevision, receive, status) {
      async function refresh() {
        if (refreshing || document.hidden) return;
        clearTimeout(timer);
        refreshing = true;
        try {
          const raw = await request(token, '/v1/workspace?since=' + currentRevision());
          if (raw) receive(snapshot(raw, workspaceID));
          status(true);
        } catch (error) {
          if (error.status === 401) return disconnect();
          status(false);
        } finally {
          refreshing = false;
          if (!document.hidden) timer = setTimeout(refresh, 2000);
        }
      }
      document.addEventListener('visibilitychange', () => document.hidden ? clearTimeout(timer) : refresh());
      window.addEventListener('online', refresh);
      window.addEventListener('pageshow', refresh);
      timer = setTimeout(refresh, 2000);
      return refresh;
    }
    return {initial, storage, post, listen, disconnect, uuid};
  }

  function authenticate(ready) {
    const form = document.querySelector('#connect');
    const field = document.querySelector('#router-token');
    const button = form.querySelector('button');
    const error = document.querySelector('#router-error');
    const login = document.querySelector('#router-login');
    login.hidden = false;
    if (!isSecureContext || window.self !== window.top) {
      field.disabled = button.disabled = true;
      error.textContent = 'Open the Router directly over HTTPS or on localhost.';
      return;
    }
    async function connect(value) {
      if (!value || button.disabled) return;
      field.disabled = button.disabled = true;
      field.value = '';
      error.textContent = '';
      button.textContent = 'Connecting…';
      let initial;
      try {
        initial = snapshot(await request(value, '/v1/workspace'));
      } catch (failure) {
        field.disabled = button.disabled = false;
        button.textContent = 'Connect';
        error.textContent = failure.status === 401 ? failure.message : 'Can’t open the Router. Check the connection and token.';
        try { sessionStorage.removeItem(tokenKey); } catch { /* No credential available on reload. */ }
        return;
      }
      try { sessionStorage.setItem(tokenKey, value); } catch { /* Ask again after a reload. */ }
      login.hidden = true;
      document.querySelector('#phone').hidden = false;
      ready(connection(value, initial));
    }
    form.addEventListener('submit', event => {
      event.preventDefault();
      connect(field.value.trim());
    });
    let remembered;
    try { remembered = sessionStorage.getItem(tokenKey); } catch { /* Manual entry still works. */ }
    connect(fragment || remembered);
    fragment = undefined;
  }

  return {authenticate, commands, snapshot, tabStorage};
})();

if (typeof module === 'object' && module.exports) module.exports = phoneRouter;

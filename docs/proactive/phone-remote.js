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

  const label = value => typeof value === 'string' && value.length > 0 && value.length <= 256;
  const count = value => Number.isSafeInteger(value) && value >= 0;
  const money = value => Number.isFinite(value) && value >= 0;
  const metered = row => count(row.inputTokens) && count(row.outputTokens) && money(row.costUSD);
  function validModels(models) {
    if (!Array.isArray(models.providers) || !models.usage) return false;
    const ids = new Set(['local']);
    for (const p of models.providers) {
      if (!p || !label(p.id) || ids.has(p.id) || p.id === 'inherit' || !label(p.name) ||
          !label(p.model) || !label(p.region) || typeof p.configured !== 'boolean') return false;
      ids.add(p.id);
    }
    const usage = models.usage;
    return ids.has(models.defaultProvider) && money(models.dailyBudgetUSD) && count(models.maxOutputTokens) &&
      label(usage.date) && count(usage.requests) && metered(usage) && money(usage.reservedUSD) &&
      (usage.estimated == null || count(usage.estimated)) &&
      (usage.lastFirstTokenMs == null || count(usage.lastFirstTokenMs)) &&
      (models.issue == null || typeof models.issue === 'string');
  }

  function effectiveProvider(models, preference) {
    if (!models) return 'local';
    const id = preference === 'inherit' ? models.defaultProvider : preference;
    return models.providers.some(p => p.id === id && p.configured) ? id : 'local';
  }

  function modelCommand(bot, models, provider) {
    if (!models || provider === bot.provider || !(['inherit', 'local'].includes(provider) ||
        models.providers.some(p => p.id === provider && p.configured))) return null;
    return {type:'model', botID:bot.id, provider, previousProvider:bot.provider};
  }

  const usd = new Intl.NumberFormat('en-US', {style:'currency', currency:'USD', maximumFractionDigits:6});
  const dollars = value => value > 0 && value < 0.000001 ? '<$0.000001' : usd.format(value);
  const tokens = value => value.toLocaleString('en-US');
  function modelSheet(current, submit) {
    const $ = id => document.getElementById(id);
    const dialog = $('model-sheet'), picker = $('reply-model'), error = $('model-error');
    const save = $('save-model'), cancel = $('cancel-model');
    let preferences, busy = false;
    function describe() {
      const {bot, models} = current();
      const id = effectiveProvider(models, picker.value);
      const provider = models.providers.find(p => p.id === id);
      const note = id !== effectiveProvider(models, bot.provider) ? ' Switching resets model context. Your messages stay here.' : '';
      $('model-region').textContent = provider ? provider.model + ' · ' + provider.region : 'Local replies';
      $('model-policy').textContent = (provider
        ? 'New questions and recent exchanges with this model go to ' + provider.name +
          '. Project files stay on your Router.'
        : 'This bot uses built-in rules. No questions go to a cloud model.') + note;
      save.disabled = busy || !modelCommand(bot, models, picker.value);
    }

    function sync(opening = false) {
      if (!opening && !dialog.open) return;
      const {bot, models} = current();
      if (!models) return dialog.close();
      const signature = JSON.stringify([bot.id, bot.provider, models.defaultProvider, models.providers]);
      if (opening || signature !== preferences) {
        preferences = signature;
        const inherited = models.providers.find(p => p.id === models.defaultProvider);
        picker.replaceChildren(new Option('Default · ' + (inherited?.name ?? 'Local'), 'inherit'),
          new Option('Local only', 'local'));
        for (const p of models.providers) {
          const option = new Option(p.name + (p.configured ? '' : ' · Needs key'), p.id);
          option.disabled = !p.configured;
          picker.append(option);
        }
        picker.value = bot.provider;
        error.hidden = opening || busy;
        error.textContent = error.hidden ? '' : 'Model settings changed. Review the current choice.';
      }
      $('model-label').textContent = 'Replies for ' + bot.name;
      $('model-issue').hidden = !models.issue;
      $('model-issue').textContent = models.issue ?? '';
      const usage = models.usage;
      $('usage-title').textContent = 'Workspace usage · ' + usage.date + ' UTC';
      $('model-cost').textContent = 'Est. ' + dollars(usage.costUSD) + ' of ' + dollars(models.dailyBudgetUSD) +
        ' daily' + (usage.reservedUSD ? ' · ' + dollars(usage.reservedUSD) + ' held' : '');
      $('model-tokens').textContent = tokens(usage.requests) + (usage.requests === 1 ? ' call' : ' calls') +
        (usage.estimated ? ' (' + tokens(usage.estimated) + ' estimated)' : '') +
        ' · ' + tokens(usage.inputTokens) + ' tokens in · ' + tokens(usage.outputTokens) + ' out';
      $('model-speed').textContent = (usage.lastFirstTokenMs == null ? '' :
        'Time to first token ' + tokens(usage.lastFirstTokenMs) + ' ms · ') +
        tokens(models.maxOutputTokens) + ' token cap per reply';
      describe();
    }

    picker.addEventListener('change', () => { error.hidden = true; describe(); });
    cancel.addEventListener('click', () => dialog.close());
    dialog.addEventListener('cancel', event => { if (busy) event.preventDefault(); });
    $('model-settings').addEventListener('submit', async event => {
      event.preventDefault();
      if (!dialog.open || busy) return;
      const {bot, models} = current();
      const command = modelCommand(bot, models, picker.value);
      if (!command) return;
      error.hidden = true;
      picker.disabled = cancel.disabled = save.disabled = busy = true;
      save.textContent = 'Saving…';
      try {
        if (await submit(command)) dialog.close();
      } finally {
        picker.disabled = cancel.disabled = busy = false;
        save.textContent = 'Save';
        sync();
      }
    });
    return {
      open() { sync(true); dialog.showModal(); dialog.scrollTop = 0; },
      sync,
      failed(message) { error.textContent = message; error.hidden = false; }
    };
  }

  const streaming = control => control.actions.length === 1 && control.actions[0].key === 'stopReply';
  function validControl(bot, item) {
    if (typeof item.id !== 'string' || typeof item.label !== 'string' || !Array.isArray(item.actions) ||
        !item.actions.every(a => a && typeof a.key === 'string' && typeof a.label === 'string')) return false;
    const role = bot.messages[item.messageID]?.role;
    // Only a pending model response can attach actions to a user's question.
    return streaming(item) ? role === 'user' :
      role === 'bot' && !item.actions.some(action => action.key === 'stopReply');
  }

  // A stream is ephemeral. Match the committed workspace, bot, request and
  // source position before putting any text on screen. Never cache it on disk.
  function liveText(frame, state) {
    const output = new Map();
    if (frame?.workspaceID !== state.workspaceID || frame.revision !== state.revision ||
        !Array.isArray(frame.replies)) return output;
    const bot = state.bots.find(b => b.id === state.selectedID);
    if (!bot) return output;
    for (const reply of frame.replies) {
      if (reply?.botID !== bot.id || typeof reply.text !== 'string' || !reply.text ||
          !bot.controls.some(c => c.id === reply.id && c.messageID === reply.messageID && streaming(c))) continue;
      output.set(reply.id, reply.text);
    }
    return output;
  }

  function snapshot(data, workspaceID) {
    if (!data || typeof data.workspaceID !== 'string' || !data.workspaceID ||
        !Number.isSafeInteger(data.revision) || (data.access != null && !['owner','read','chat'].includes(data.access)) ||
        (data.capabilities != null && (!Array.isArray(data.capabilities) || !data.capabilities.every(label))) ||
        !Array.isArray(data.bots) || !data.bots.length ||
        !Array.isArray(data.sources) || !data.sources.every(id => typeof id === 'string')) {
      throw new Error('Router returned an invalid workspace.');
    }
    if ('baseRevision' in data) throw new Error('Refresh this conversation.');
    if (workspaceID && data.workspaceID !== workspaceID) {
      throw new Error('The Router workspace changed. Disconnect and sign in again.');
    }
    if (data.models != null && !validModels(data.models)) throw new Error('Router returned invalid model settings.');
    const ids = new Set();
    for (const bot of data.bots) {
      if (!bot || typeof bot.id !== 'string' || !bot.id || ids.has(bot.id) || typeof bot.name !== 'string' ||
          !Array.isArray(bot.messages) || !bot.messages.every(m => m && ['bot','user'].includes(m.role) &&
            typeof m.text === 'string' && Number.isFinite(m.at)) ||
          !Array.isArray(bot.followUps) || !Array.isArray(bot.controls) ||
          ![...bot.followUps, ...bot.controls].every(item => item && count(item.version) && count(item.messageID)) ||
          !bot.followUps.every(item => item.botID === bot.id && Number.isSafeInteger(item.id) &&
            bot.messages[item.messageID]?.role === 'bot') ||
          !bot.controls.every(item => validControl(bot, item)) ||
          (data.models && !['inherit','local'].includes(bot.provider) &&
            !data.models.providers.some(p => p.id === bot.provider)) ||
          !bot.messages.every(({modelInfo:info, role}) => info == null || (role === 'bot' &&
            label(info.provider) && label(info.model) && metered(info) &&
            (info.firstTokenMs == null || count(info.firstTokenMs)) &&
            (info.estimated == null || typeof info.estimated === 'boolean'))) ||
          !bot.messages.every((m, i) => m.briefSources == null ||
            (m.role === 'bot' && Array.isArray(m.briefSources) && new Set(m.briefSources).size === m.briefSources.length &&
              m.briefSources.every(n => count(n) && n < i && bot.messages[n]?.role === 'user'))) ||
          !bot.messages.every((message, index) => validReceipt(bot, message, index))) {
        throw new Error('Router returned an invalid chat.');
      }
      ids.add(bot.id);
      bot.draft = '';
    }
    return data;
  }

  // Keep the exact revision used for each in-flight request. The UI updates
  // selection and drafts in place, so only retain immutable message arrays.
  function cursorFor(data) {
    if (!data.capabilities?.includes('delta') || !/^[A-Za-z0-9_.-]+$/.test(data.workspaceID)) return null;
    return {workspaceID:data.workspaceID, revision:data.revision,
      messages:new Map(data.bots.map(bot => [bot.id, bot.messages]))};
  }

  function expand(data, base) {
    if (!Object.hasOwn(data, 'baseRevision')) return data;
    if (!base || data.workspaceID !== base.workspaceID || data.baseRevision !== base.revision ||
        !count(data.revision) || data.revision < base.revision || !Array.isArray(data.bots)) {
      throw new Error('Refresh this conversation.');
    }
    const pending = new Set(base.messages.keys());
    if (data.revision === base.revision && (data.bots.length !== pending.size ||
        data.bots.some(bot => !pending.has(bot.id) || bot.messages?.length !== 0))) throw new Error('Refresh this conversation.');
    const bots = data.bots.map(({messageStart, messageCount, messages, ...bot}) => {
      const before = base.messages.get(bot.id) ?? [];
      if (messageStart !== before.length || !Array.isArray(messages) ||
          messageStart + messages.length !== messageCount) throw new Error('Refresh this conversation.');
      pending.delete(bot.id);
      return {...bot, messages:messages.length ? before.concat(messages) : before};
    });
    if (pending.size) throw new Error('Refresh this conversation.');
    const {baseRevision, ...result} = data;
    return {...result, bots};
  }

  async function request(token, path, command, base) {
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), 12000);
    try {
      const response = await fetch(path, {
        method:command ? 'POST' : 'GET', signal:controller.signal,
        cache:'no-store', credentials:'omit', redirect:'error', mode:'same-origin', referrerPolicy:'same-origin',
        headers:{Authorization:'Bearer ' + token,
          ...(base ? {'X-Proactive-Base':base.workspaceID + ':' + base.revision} : {}), ...(command ? {'Content-Type':'application/json'} : {})},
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
        // A failed POST may have reached the Router. A new provider cannot
        // inherit that send permission, even if a second device changed it.
        try { receipt = pending.get(key) ?? JSON.parse(storage.getItem(key)); } catch { /* Keep the tab copy. */ }
        const provider = command.expectedProvider ?? 'local';
        if (receipt?.requestID === draftID && receipt.provider !== provider) {
          throw Object.assign(new Error('The reply model changed. Switch back or edit this draft before sending again.'), {status:409});
        }
        receipt = {requestID:draftID, provider};
        pending.set(key, receipt);
        try { storage.setItem(key, JSON.stringify(receipt)); } catch { /* Keep the tab copy. */ }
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
      if (pending.get(key)?.requestID === receipt.requestID || !pending.has(key)) {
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
    let latest = cursorFor(initial);
    async function fetchUpdate(path, command) {
      const base = latest;
      const raw = await request(token, path, command, base);
      if (!raw) return null;
      let data;
      try {
        data = snapshot(expand(raw, base), workspaceID);
      } catch (error) {
        if (!base || raw.workspaceID !== workspaceID || !Object.hasOwn(raw, 'baseRevision')) throw error;
        // Refresh only the read. A POST might already have been accepted.
        data = snapshot(await request(token, '/v1/workspace'), workspaceID);
        if (command?.type === 'create' && data.bots.some(b => b.id === raw.selectedID)) {
          data.selectedID = raw.selectedID;
        }
      }
      if (!latest || data.revision >= latest.revision) latest = cursorFor(data);
      return data;
    }
    const post = commands(workspaceID, storage, data => fetchUpdate('/v1/commands', data));
    let timer, refreshing = false;
    function listen(currentRevision, receive, status) {
      async function refresh() {
        if (refreshing || document.hidden) return;
        clearTimeout(timer);
        refreshing = true;
        try {
          const data = await fetchUpdate('/v1/workspace?since=' + currentRevision());
          if (data) receive(data);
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
    // Only the visible chat needs the faster, text-only feed. No overlapping
    // polls, and no more work once a durable completion replaces Stop.
    function watchReplies(activeState, paint, refresh) {
      let next, running = false;
      async function watch() {
        clearTimeout(next);
        if (running || document.hidden || !activeState()) return;
        running = true;
        let delay = 200;
        try {
          const frame = await request(token, '/v1/streams');
          if (document.hidden || !activeState() || frame?.workspaceID !== workspaceID) return;
          if (frame.revision > activeState().revision) await refresh();
          const state = activeState();
          if (!document.hidden && state) paint(liveText(frame, state));
        } catch (error) {
          if (error.status === 401) return disconnect();
          delay = 2000; // The normal snapshot poll handles connection status.
        } finally {
          running = false;
          if (!document.hidden && activeState()) next = setTimeout(watch, delay);
        }
      }
      document.addEventListener('visibilitychange', watch);
      window.addEventListener('pageshow', watch);
      return watch;
    }
    return {initial, storage, post, listen, watchReplies, disconnect, uuid};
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

  return {authenticate, commands, cursorFor, expand, snapshot, tabStorage, streaming, liveText, effectiveProvider, modelCommand,
    modelSheet, dollars};
})();

if (typeof module === 'object' && module.exports) module.exports = phoneRouter;

'use strict';

// Served only by the Router, never included in the offline shell. The fragment
// is removed before rendering and never used as a query string or cookie.
const phoneRouter = (() => {
  const projects = typeof module === 'object' && module.exports ? require('./phone-projects.js') : phoneProjects;
  const tokenKey = 'proactive:router:token:v1';
  const uuid = () => crypto.randomUUID();
  const networkError = 'Couldn’t confirm the update. Check your connection and try again.';
  // Partition tab hints by credential without writing the credential itself to
  // a storage key. Likewise, an uncertain dispatch only keeps a fingerprint.
  async function fingerprint(text) {
    const hash = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text));
    return Array.from(new Uint8Array(hash), n => n.toString(16).padStart(2, '0')).join('');
  }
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

  const permissions = ['dispatch', 'stop', 'send', 'cloud'];
  const phases = ['proposed', 'queued', 'running', 'stopping', 'stopped', 'failed', 'draft', 'review', 'handoff',
    'kept', 'sending', 'accepted', 'unknown', 'checking', 'sent', 'blocked'];
  const taskActions = ['start', 'stop', 'dismiss', 'edit', 'review', 'keep', 'send', 'check', 'handoff', 'resume'];
  const nonblank = (text, max) => typeof text === 'string' && !!text.trim() && text.length <= max;
  const address = text => nonblank(text, 254) && /^[^\s@,;<>]+@[^\s@,;<>]+$/.test(text);
  const subject = text => nonblank(text, 160) && !/[\r\n]/.test(text);

  function validExecution(e) {
    return label(e.device) && typeof e.scoped === 'boolean' &&
      Array.isArray(e.permissions) && e.permissions.every(key => permissions.includes(key)) &&
      Array.isArray(e.hosts) && e.hosts.every(host => host && label(host.id) && label(host.label) &&
        typeof host.online === 'boolean' && typeof host.remote === 'boolean' &&
        (host.botIDs == null || (Array.isArray(host.botIDs) && host.botIDs.every(label)))) &&
      new Set(e.hosts.map(host => host.id)).size === e.hosts.length &&
      (e.mailFrom == null || address(e.mailFrom));
  }

  function validCard(bot, item, execution) {
    const c = item.card;
    return !!execution && label(item.id) && label(item.label) &&
      ['brief', 'email'].includes(c.kind) && phases.includes(c.phase) &&
      label(c.hostID) && label(c.host) && typeof c.remote === 'boolean' &&
      nonblank(c.instruction, 2000) && typeof c.body === 'string' && typeof c.detail === 'string' &&
      count(c.revision) && Number.isFinite(c.updatedAt) && (c.requestID == null || label(c.requestID)) &&
      (c.kind !== 'email' || (address(c.to) && subject(c.subject))) &&
      (c.from == null || address(c.from)) && (c.receipt == null || typeof c.receipt === 'string') &&
      (c.decisionID == null || (item.actions.some(a => a.key === 'send') && label(c.decisionID))) &&
      (c.expiresAt == null || (Number.isFinite(c.expiresAt) && Math.abs(c.expiresAt) < 8640000000000)) &&
      (c.resultMessageID == null || (count(c.resultMessageID) && c.resultMessageID > item.messageID &&
        bot.messages[c.resultMessageID]?.role === 'bot')) &&
      new Set(item.actions.map(a => a.key)).size === item.actions.length &&
      item.actions.every(a => taskActions.includes(a.key) && label(a.label) &&
        (a.key !== 'send' || (c.kind === 'email' && c.phase === 'review' && c.from &&
          c.from === execution.mailFrom && c.expiresAt > 0 && label(c.decisionID) && nonblank(c.body, 4000))));
  }

  // The Router owns all decisions. This only prevents a stale sheet, another
  // bot's card or an offline host from presenting an action as available.
  function canDispatch(state, host) {
    return ['owner','chat'].includes(state.access) && state.execution?.permissions.includes('dispatch') &&
      !!host?.online && (!host.botIDs || host.botIDs.includes(state.selectedID)) &&
      (!host.remote || state.execution.permissions.includes('cloud'));
  }

  // Only a new sheet can pick a local default. A heartbeat cannot choose a
  // remote worker or silently replace the host the user already reviewed.
  function taskHostSelection(state, previous) {
    const hosts = state.execution?.hosts ?? [];
    const selected = hosts.find(h => canDispatch(state, h) && (previous === undefined ? !h.remote :
      previous && h.id === previous.id && h.remote === previous.remote && h.label === previous.label));
    return selected?.id ?? '';
  }

  function taskCommand(state, bot, input) {
    const {hostID, kind, instruction, to, subject:title} = input;
    const host = state.execution?.hosts.find(h => h.id === hostID);
    if (state.selectedID !== bot.id || !canDispatch(state, host) ||
        !['brief', 'email'].includes(kind) || !nonblank(instruction, 2000)) return null;
    const command = {type:'dispatch', botID:bot.id, hostID, kind, instruction};
    if (kind === 'brief') return command;
    if (!address(to) || !subject(title)) return null;
    return {...command, to, subject:title};
  }

  function taskControl(state, botID, item, action, body, at = Date.now() / 1000) {
    const e = state.execution;
    if (!e || !['owner','chat'].includes(state.access) || state.selectedID !== botID) return null;
    const current = state.bots.find(b => b.id === botID)?.controls.find(c => c.id === item.id);
    if (!current?.card || current.version !== item.version || current.messageID !== item.messageID ||
        !current.actions.some(a => a.key === action) || JSON.stringify(item.card) !== JSON.stringify(current.card)) return null;
    const c = current.card;
    if (action === 'start') {
      const host = e.hosts.find(h => h.id === c.hostID);
      if (!canDispatch(state, host) || host.remote !== c.remote || host.label !== c.host) return null;
    }
    if (action === 'send' && (!e.permissions.includes('send') || !e.mailFrom || c.from !== e.mailFrom ||
        c.phase !== 'review' || !label(c.decisionID) || !c.body || !(c.expiresAt > at))) return null;
    if (['edit','dismiss','handoff','resume'].includes(action) && !e.permissions.includes('dispatch')) return null;
    // The phone can only request or cancel an in-person step. Opening an
    // application and disclosing the text are separate choices on the Mac.
    if (['handoff','resume'].includes(action) && (c.remote || c.kind !== 'email' ||
        c.phase !== (action === 'handoff' ? 'draft' : 'handoff'))) return null;
    if (action === 'stop' && !e.permissions.includes('stop')) return null;
    if (['review','check'].includes(action) && (!e.permissions.includes('send') || !e.mailFrom)) return null;
    if (action === 'edit' && !nonblank(body, 4000)) return null;
    return {type:'control', botID, id:item.id, version:item.version, action,
      ...(action === 'start' && {hostID:c.hostID}),
      ...(action === 'edit' && {body}), ...(action === 'send' && {decisionID:c.decisionID})};
  }

  function taskSheet(current, submit, reveal) {
    const $ = name => document.getElementById('task-' + name);
    const dialog = $('sheet'), save = $('save'), cancel = $('cancel'), error = $('error');
    const kind = $('kind'), host = $('host'), field = $('instruction'), to = $('to'), title = $('subject');
    let target, busy = false, hostsKey, previousHosts;
    function failed(message) {
      error.textContent = message;
      error.hidden = !message;
    }
    function value() {
      const state = current();
      if (target.item) return taskControl(state, target.botID, target.item, 'edit', field.value);
      return taskCommand(state, {id:target.botID}, {kind:kind.value, hostID:host.value, instruction:field.value,
        to:to.value.trim(), subject:title.value.trim()});
    }
    function sync() {
      if (!dialog.open) return;
      const state = current(), e = state.execution;
      if (!e || target.botID !== state.selectedID) return dialog.close();
      const bot = state.bots.find(b => b.id === target.botID);
      const {item, access} = target;
      cancel.disabled = busy;
      const hosts = e.hosts.filter(h => !h.botIDs || h.botIDs.includes(target.botID));
      if (access) {
        const rights = {dispatch:'Prepare tasks', stop:'Stop work', send:'Send approved email', cloud:'Use remote workers'};
        const allowed = state.access === 'read' ? [] : e.permissions.map(key => rights[key]);
        $('context').textContent = [e.device, e.scoped ? 'Bots · ' + state.bots.map(b => b.name).join(', ') : 'All bots',
          state.access === 'read' ? 'Read only' : state.access === 'owner' ? 'Owner' : 'Chat',
          allowed.length ? allowed.join(' · ') : 'No task permissions',
          ...hosts.map(h => h.label + ' · ' + (h.remote ? 'Remote' : 'Local') + (h.online ? ' online' : ' offline')),
          e.mailFrom ? 'Mail account · ' + e.mailFrom : 'Email sending unavailable'].join('\n');
        return;
      }
      const editing = !!item, email = kind.value === 'email';
      $('context').textContent = bot.name + ' · ' + (editing ? 'Version ' + item.card.revision : 'Review before starting');
      if (editing) {
        const latest = bot.controls.find(c => c.id === item.id);
        const stale = !taskControl(state, target.botID, item, 'edit', item.card.body);
        $('conflict').hidden = !stale || !latest?.card.body;
        $('conflict').querySelector('p').textContent = stale ? latest?.card.body ?? '' : '';
        if (stale && !busy) failed('The task changed. Copy your edits and reopen the current version.');
      } else {
        const signature = JSON.stringify([hosts, e.permissions, state.access]);
        if (signature !== hostsKey) {
          const previous = hostsKey ? previousHosts.find(h => h.id === host.value) ?? null : undefined;
          const placeholder = new Option('Choose a host…', '');
          placeholder.disabled = true;
          host.replaceChildren(placeholder);
          for (const row of hosts) {
            const option = new Option(row.label + (row.remote ? ' · Remote' : ' · Local') +
              (row.online ? '' : ' · Offline'), row.id);
            option.disabled = !canDispatch(state, row);
            host.append(option);
          }
          host.value = taskHostSelection(state, previous);
          previousHosts = hosts;
          hostsKey = signature;
        }
        const selected = hosts.find(h => h.id === host.value);
        $('scope').textContent = !canDispatch(state, selected) ? 'Choose an available host. Nothing will be queued while offline.' :
          (selected.remote ? 'The remote worker' : 'The Router host') +
          ' receives only your notes. No chat history, file access or model charges.';
        $('email').hidden = !email;
        $('mail').textContent = e.mailFrom && e.permissions.includes('send') ?
          'From ' + e.mailFrom + '. Sending requires separate approval.' : 'Draft only. Sending is unavailable on this device.';
      }
      const max = editing ? 4000 : 2000;
      $('prompt').textContent = editing ? 'Draft' : email ? 'Notes for your email' : 'Notes for your brief';
      $('limit').textContent = field.value.length.toLocaleString('en-US') + ' / ' + max.toLocaleString('en-US');
      field.setAttribute('aria-invalid', String(field.value.length > max));
      for (const el of [field, host, kind, to, title]) el.disabled = busy;
      title.setAttribute('aria-invalid', String(title.value.length > 0 && !subject(title.value.trim())));
      to.setAttribute('aria-invalid', String(to.value.length > 0 && !address(to.value.trim())));
      save.disabled = busy || !value();
      save.textContent = busy ? 'Saving…' : editing ? 'Save' : 'Preview';
    }
    function open(item = null, access = false) {
      if (busy || dialog.open) return;
      target = {item, botID:current().selectedID, access};
      $('title').textContent = access ? 'Device access' : item ? 'Edit draft' : 'New task';
      cancel.textContent = access ? 'Done' : 'Cancel';
      $('fields').hidden = save.hidden = access;
      $('create').hidden = !!item;
      $('conflict').hidden = true;
      hostsKey = null;
      kind.value = item?.card.kind ?? 'brief';
      field.value = item?.card.body ?? '';
      field.placeholder = 'Add the facts you want included…';
      to.value = title.value = '';
      failed('');
      dialog.showModal();
      sync();
      dialog.scrollTop = 0;
      (item ? field : $('title')).focus({preventScroll:true});
    }
    cancel.onclick = () => dialog.close();
    dialog.addEventListener('cancel', event => { if (busy) event.preventDefault(); });
    dialog.addEventListener('close', () => {
      target = null;
      for (const el of [field, to, title]) el.value = '';
      $('conflict').querySelector('p').textContent = '';
    });
    dialog.addEventListener('input', () => { failed(''); sync(); });
    dialog.addEventListener('change', sync);
    save.onclick = async () => {
      if (busy || !dialog.open || target.access) return;
      const command = value();
      if (!command) return sync();
      busy = true;
      failed('');
      sync();
      try {
        const result = await submit(command);
        if (result && dialog.open) {
          const {item, botID} = target;
          dialog.close();
          reveal(botID, item?.id ?? result.createdTaskID);
        }
      } finally {
        busy = false;
        sync();
      }
    };
    return {open, sync, failed};
  }

  const streaming = control => control.actions.length === 1 && control.actions[0].key === 'stopReply';
  function validControl(bot, item, execution) {
    if (typeof item.id !== 'string' || typeof item.label !== 'string' || !Array.isArray(item.actions) ||
        !item.actions.every(a => a && typeof a.key === 'string' && typeof a.label === 'string')) return false;
    const role = bot.messages[item.messageID]?.role;
    if (item.card != null) return role === 'bot' && validCard(bot, item, execution);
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
    if (data.execution != null && !validExecution(data.execution)) throw new Error('Router returned invalid task access.');
    const ids = new Set();
    for (const bot of data.bots) {
      if (!bot || typeof bot.id !== 'string' || !bot.id || ids.has(bot.id) || typeof bot.name !== 'string' ||
          !Array.isArray(bot.messages) || !bot.messages.every(m => m && ['bot','user'].includes(m.role) &&
            typeof m.text === 'string' && Number.isFinite(m.at)) ||
          !Array.isArray(bot.followUps) || !Array.isArray(bot.controls) ||
          ![...bot.followUps, ...bot.controls].every(item => item && count(item.version) && count(item.messageID)) ||
          !bot.followUps.every(item => item.botID === bot.id && Number.isSafeInteger(item.id) &&
            bot.messages[item.messageID]?.role === 'bot') ||
          !projects.valid(bot, true) ||
          !bot.controls.every(item => validControl(bot, item, data.execution)) ||
          new Set(bot.controls.map(item => item.id)).size !== bot.controls.length ||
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
        const sensitive = command.type === 'dispatch' || (command.type === 'control' && ['edit','send'].includes(command.action));
        const signature = sensitive ? await fingerprint(JSON.stringify(command)) : JSON.stringify(command);
        try { receipt = pending.get(key) ?? JSON.parse(storage.getItem(key)); } catch { /* Ignore broken hints. */ }
        if (receipt?.signature !== signature) {
          receipt = {signature, requestID:uuid()};
          pending.set(key, receipt);
          try { storage.setItem(key, JSON.stringify(receipt)); } catch { /* Retain in memory. */ }
        }
      }
      const result = snapshot(await execute({...command, workspaceID, requestID:receipt.requestID}), workspaceID);
      if (command.type === 'dispatch') {
        const bot = result.bots.find(b => b.id === command.botID);
        result.createdTaskID = bot?.controls.find(c => c.card?.requestID === receipt.requestID)?.id;
      }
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

  function connection(token, initial, credentialID) {
    const {workspaceID} = initial;
    const storage = tabStorage(credentialID ? workspaceID + ':' + credentialID : workspaceID);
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
    const computer = typeof phoneComputer === 'undefined' ? null : phoneComputer.transport(token, workspaceID);
    return {initial, storage, post, computer, listen, watchReplies, disconnect, uuid};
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
      let initial, credentialID;
      try {
        initial = snapshot(await request(value, '/v1/workspace'));
        if (initial.execution) credentialID = await fingerprint(value);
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
      ready(connection(value, initial, credentialID));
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
    modelSheet, dollars, taskSheet, taskHostSelection, taskCommand, taskControl};
})();

if (typeof module === 'object' && module.exports) module.exports = phoneRouter;

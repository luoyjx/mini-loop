// Render one evolving card inside a single fictional conversation.
(() => {
  const { start, transition, sample, fixtures } = DispatchStudy;
  const byId = id => document.getElementById(id);
  const picker = byId('scenario');
  const contents = byId('contents');
  const actions = byId('actions');
  for (const [id, name] of Object.entries(fixtures)) picker.add(new Option(name, id));
  let state;
  let timer;

  function step(snapshot, type, body) {
    if (state !== snapshot) return; // Ignore callbacks left by a previous simulation.
    const next = transition(state, { type, version: snapshot.version, body });
    if (next !== state) show(next);
  }

  function append(tag, text = '', parent = contents, className = '') {
    const el = document.createElement(tag);
    el.textContent = text;
    el.className = className;
    parent.append(el);
    return el;
  }

  function facts(rows) {
    const list = append('dl');
    for (const [label, value] of rows) {
      append('dt', label, list);
      append('dd', value, list);
    }
  }

  function show(next) {
    clearTimeout(timer);
    const focusInside = byId('card').contains(document.activeElement);
    state = next;
    const { scenario, stage, revision, body, review, submitted } = next;
    const offline = scenario === 'offline';
    const reader = scenario === 'reader';
    const status = (label, kind = '') => {
      byId('status').className = kind;
      byId('status').textContent = label;
    };
    const hint = text => append('p', text, contents, 'hint');
    const button = (type, label, style = '') => {
      const el = append('button', label, actions, style);
      el.onclick = () => step(next, type, byId('body')?.value);
      return el;
    };
    const later = (type, ms) => { timer = setTimeout(() => step(next, type), ms); };
    const keep = () => button('keep', 'Keep draft');
    const more = (title, text, style = '') => {
      const details = append('details');
      append('summary', title, details);
      append('p', text, details, style);
    };
    const message = (mail, full = false) => {
      const rows = [['To', mail.to], ['Subject', mail.subject]];
      if (full) rows.unshift(['From', mail.from]);
      facts(rows);
      append('p', mail.body, contents, 'mail');
    };
    const host = byId('host');
    host.className = offline || reader ? 'warn' : 'good';
    host.textContent = 'Studio Mac · ' + (offline ? 'Offline' : reader ? 'View only' : 'Online');
    contents.replaceChildren();
    actions.replaceChildren();
    switch (stage) {
      case 'proposal': {
        status('Suggested task');
        facts([['Run on', 'Studio Mac · Local writer'], ['Read', 'Atlas.md · Launch dates only'],
          ['Result', 'Private draft in this chat']]);
        more('What can this task access?', 'One read of the launch dates. Only the draft returns to this bot. No external model, mailbox access, or usage fees.');
        if (offline) hint('The Mac is offline. Nothing was queued. Reconnect and review before starting.');
        if (reader) hint('You can view this conversation. Only a trusted device can start work.');
        if (!offline && !reader) button('draft', 'Draft on Mac', 'primary');
        if (!reader) button('dismiss', 'Not now');
        break;
      }
      case 'dismissed':
        status('Dismissed');
        hint('No task was started. I’ll keep watching the launch date.');
        break;
      case 'queued':
        status('Waiting for Studio Mac');
        hint('Request received. Waiting for the Mac to accept it.');
        button('stop', 'Stop task', 'stop');
        later('accepted', 900);
        break;
      case 'running':
        status('Drafting on Studio Mac');
        hint('The Mac accepted your task. The local writer is using the launch dates in Atlas.md.');
        button('stop', 'Stop task', 'stop');
        later('ready', 3500);
        break;
      case 'stopping':
        status('Stop requested', 'warn');
        hint('Waiting for Studio Mac to confirm.');
        later('ack', 900);
        break;
      case 'stopped':
        status('Stopped on Studio Mac');
        hint('The Mac confirmed the stop. No email was sent.');
        break;
      case 'draft':
        status('Draft ready · Version ' + revision, 'good');
        message({ ...sample, body });
        hint('Only visible here. Sending needs your approval.');
        button('review', 'Review email', 'primary');
        button('edit', 'Edit');
        keep();
        break;
      case 'edit': {
        status('Editing draft');
        const label = append('label', 'Message to Maya');
        const field = append('textarea', '', label);
        field.id = 'body';
        field.value = body;
        field.maxLength = 1000;
        const save = button('save', 'Save draft', 'primary');
        field.oninput = () => { save.disabled = !field.value.trim(); };
        button('back', 'Cancel');
        field.focus();
        break;
      }
      case 'handoff':
        status('Sign in on Studio Mac', 'warn');
        append('p', 'Open Mail on your Mac and sign in there. Keep passwords and codes out of chat.');
        hint('You’ll review the email after sign-in.');
        button('verified', 'Simulate Mac sign-in', 'primary');
        keep();
        break;
      case 'review': {
        status('One-time send · External recipient', 'warn');
        message(review, true);
        const clock = append('p', '', contents, 'hint');
        const tick = () => {
          if (next !== state) return;
          const ms = review.until - Date.now();
          if (ms <= 0) return step(next, 'expire');
          clock.textContent = 'Mail on Studio Mac · Version ' + revision + ' · Review expires in ' + Math.ceil(ms / 1000) + 's';
          timer = setTimeout(tick, Math.min(ms, 1000));
        };
        button('send', 'Send once', 'primary');
        button('edit', 'Edit');
        keep();
        tick();
        break;
      }
      case 'expired':
      case 'changed':
        status(stage === 'expired' ? 'Review expired' : 'Edited on Studio Mac', 'warn');
        hint('Nothing was sent. Review version ' + revision + ' before sending.');
        if (stage === 'changed') {
          more('Your previous version', next.previous, 'mail');
          message({ ...sample, body });
        }
        button('review', 'Review again', 'primary');
        keep();
        break;
      case 'revoked':
        status('Send access revoked', 'warn');
        hint('Mail access was removed before the send. Your draft is still here. Nothing was sent.');
        message({ ...sample, body });
        break;
      case 'kept':
        status('Draft kept in this chat', 'good');
        message({ ...sample, body });
        hint('Nothing was sent.');
        break;
      case 'sending':
        status('Waiting for Mail');
        hint('One send requested. Waiting for a receipt.');
        later('ack', 900);
        break;
      case 'unknown':
        status('Send status unknown', 'warn');
        hint('The connection dropped. Check only this message’s receipt in Sent on Studio Mac. This won’t send another email.');
        button('check', 'Check receipt', 'primary');
        break;
      case 'checking':
        status('Checking the original request');
        hint('Looking for a matching receipt. No second email will be sent.');
        later('found', 850);
        break;
      case 'sent':
        status('Simulated send confirmed', 'good');
        facts([['To', submitted.to], ['Subject', submitted.subject], ['Sent by', 'Studio Mac · Version ' + submitted.revision],
          ['Receipt', next.receipt + (scenario === 'lost' ? ' · Found in Sent' : '')]]);
        more('View submitted email', submitted.body, 'mail');
        hint('Simulated Sent item only. No real email was sent.');
        break;
    }
    if (focusInside && stage !== 'edit') byId('task').focus({ preventScroll: true });
    if (stage !== 'proposal') byId('card').scrollIntoView({ block: 'nearest' });
  }

  function reset() {
    show(start(picker.value));
    window.scrollTo(0, 0);
  }
  byId('reset').onclick = reset;
  picker.onchange = reset;
  reset();
})();

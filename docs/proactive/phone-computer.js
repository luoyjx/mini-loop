'use strict';

// Loaded by the connected Router only. Computer packets never pass through
// chat commands, draft recovery, task receipts or persistent browser storage.
const phoneComputer = (() => {
  const kinds = {browser:'Remote browser', desktop:'Cloud computer', vnc:'VNC desktop'};
  const keys = ['Enter','Tab','Escape','Backspace','Delete','ArrowLeft','ArrowRight','ArrowUp','ArrowDown',
    'Home','End','PageUp','PageDown'];
  const textOK = value => typeof value === 'string' && /^[ -~]{1,120}$/.test(value);
  const label = value => typeof value === 'string' && value.trim() && value.length <= 256 &&
    !/[\u0000-\u001f\u007f\u202a-\u202e\u2066-\u2069]/.test(value);

  // A malformed computer listing disables just this feature.
  function safeWeb(value) {
    if (typeof value !== 'string' || value.length > 256 ||
        !/^https:\/\/[a-z0-9.-]+(?::[0-9]+)?(?:\/[a-zA-Z0-9._~\/-]*)?$/.test(value)) return false;
    try {
      const url = new URL(value);
      return url.hostname.includes('.') && !/^[0-9.]+$/.test(url.hostname) &&
        !url.hostname.endsWith('.localhost') && !url.pathname.includes('//') &&
        (url.href === value || url.origin === value);
    } catch { return false; }
  }
  function targets(state) {
    const rows = state.execution?.computers;
    if (!['owner','chat'].includes(state.access) || !Array.isArray(rows) ||
        new Set(rows.map(c => c?.id)).size !== rows.length) return [];
    return rows.filter(c => label(c?.id) && label(c.label) && label(c.version) &&
      typeof c.kind === 'string' && Object.hasOwn(kinds,c.kind) &&
      Array.isArray(c.botIDs) && c.botIDs.includes(state.selectedID) &&
      (c.transport === 'web' ? c.access === 'open' && safeWeb(c.destination) :
        c.transport === 'vnc' && label(c.destination) && ['view','control'].includes(c.access)));
  }
  function approved(state, botID, row, mode) {
    return state.selectedID === botID && targets(state).some(c =>
      ['id','version','transport','label','destination','kind','access'].every(key => c[key] === row[key]) &&
      (mode === c.access || mode === 'view' && c.access === 'control'));
  }

  function point(rect, width, height, x, y) {
    if (![rect.width,rect.height,rect.left,rect.top,width,height,x,y].every(Number.isFinite) ||
        Math.min(rect.width,rect.height,width,height) <= 0) return null;
    const scale = Math.min(rect.width / width, rect.height / height);
    const px = (x - rect.left - (rect.width - width * scale) / 2) / scale;
    const py = (y - rect.top - (rect.height - height * scale) / 2) / scale;
    if (px < 0 || px > width || py < 0 || py > height) return null;
    return {x:Math.min(width-1,Math.floor(px)), y:Math.min(height-1,Math.floor(py))};
  }

  const lost = 'Connection interrupted. Check the computer before reconnecting.';
  const changed = 'Access changed. Close this window and review your available computers.';
  const unavailable = 'This computer is busy or its settings changed. Close any active session and check access again.';
  function transport(token, workspaceID, send = fetch) {
    return async (botID, command, signal) => {
      const controller = new AbortController();
      const stop = () => controller.abort();
      const timeout = setTimeout(stop, command.type === 'connect' ? 20000 : 10000);
      try {
        if (signal?.aborted) throw Error(lost);
        signal?.addEventListener('abort', stop, {once:true});
        const response = await send('/v1/computers', {
          method:'POST', signal:controller.signal, keepalive:command.type === 'close',
          headers:{Authorization:'Bearer ' + token,'Content-Type':'application/json'},
          mode:'same-origin', cache:'no-store', credentials:'omit', referrerPolicy:'same-origin', redirect:'error',
          body:JSON.stringify({...command,workspaceID,botID})
        });
        if (command.type === 'frame' && response.status === 204) return null;
        if (response.status === 409 && command.type === 'connect') throw Error(unavailable);
        if (response.status !== 200) throw Error([401,403,409,422].includes(response.status) ? changed : lost);
        if (command.type !== 'frame') return await response.json();
        const max = 36 * 1024 * 1024;
        if (response.headers.get('content-type')?.split(';')[0] !== 'image/png' ||
            Number(response.headers.get('content-length')) > max) throw Error(lost);
        const image = await response.blob();
        if (!image.size || image.size > max) throw Error(lost);
        return image;
      } finally {
        clearTimeout(timeout);
        signal?.removeEventListener('abort', stop);
      }
    };
  }

  // Each explicit connection owns its completion callbacks. Dismissal while
  // connecting must release a late lease even if a new sheet has opened.
  function session(request, botID, row, mode, current, end) {
    const controller = new AbortController();
    let lease, expiry, busy = false;
    const valid = () => !controller.signal.aborted && approved(current(),botID,row,mode) &&
      (!lease || lease.expiresAt * 1000 > Date.now());
    const closeRemote = sessionID => request(botID,{type:'close',sessionID}).catch(() => {});
    function stop(reason) {
      if (controller.signal.aborted) return;
      controller.abort();
      clearTimeout(expiry);
      if (lease) closeRemote(lease.sessionID);
      end(reason);
    }
    function check() {
      if (valid()) return true;
      stop(changed);
      return false;
    }
    async function connect() {
      if (!check()) return;
      const reply = await request(botID,{type:'connect',id:row.id,version:row.version,mode},controller.signal);
      if (mode === 'open') {
        if (!check()) return;
        if (reply?.url !== row.destination || !safeWeb(reply.url)) throw Error(changed);
        return {url:reply.url};
      }
      if (!label(reply?.sessionID)) throw Error(lost);
      const {width,height,sessionID,expiresAt} = reply;
      if (!check() || mode !== reply.mode || !Number.isFinite(expiresAt) || expiresAt * 1000 <= Date.now() ||
          ![width,height].every(n => Number.isSafeInteger(n) && n > 0 && n <= 4096) || width * height > 8400000) {
        closeRemote(sessionID);
        throw Error(lost);
      }
      lease = reply;
      expiry = setTimeout(() => stop('Session expired. Reconnect to continue.'),
        Math.min(900000,expiresAt * 1000 - Date.now()));
      return {width,height,expiresAt};
    }
    async function frame() {
      if (!lease || !check()) return;
      const image = await request(botID,{type:'frame',sessionID:lease.sessionID},controller.signal);
      if (check()) return image;
    }
    async function input(packet) {
      if (!lease || mode !== 'control' || busy || !check()) return false;
      let gesture;
      if (packet.action === 'text' && textOK(packet.text)) gesture = {action:'text',text:packet.text};
      else if (packet.action === 'key' && keys.includes(packet.key)) gesture = {action:'key',key:packet.key};
      else if (['click','rightClick','scrollUp','scrollDown'].includes(packet.action) &&
          Number.isInteger(packet.x) && packet.x >= 0 && packet.x < lease.width &&
          Number.isInteger(packet.y) && packet.y >= 0 && packet.y < lease.height) {
        gesture = {action:packet.action,x:packet.x,y:packet.y};
      } else return false;
      busy = true;
      try {
        const result = await request(botID,{...gesture,type:'input',sessionID:lease.sessionID},controller.signal);
        if (result?.ok !== true) throw Error(lost);
        return check();
      } finally { busy = false; }
    }
    return {connect, frame, input, stop, check};
  }

  function sheet(current, request) {
    const el = name => document.getElementById('computer-' + name);
    const dialog = el('sheet'), target = el('target'), modes = el('modes'), connect = el('connect');
    const canvas = el('screen'), field = el('text'), type = el('type'), link = el('link');
    const done = el('done'), error = el('error'), pointer = el('pointer'), key = el('key');
    const choices = () => targets(current());
    const available = () => choices().length > 0;
    const control = modes.querySelector('[value="control"]');
    const view = modes.querySelector('[value="view"]');
    const controls = el('input').querySelectorAll('input,button,select');
    const busy = value => {
      controls.forEach(node => node.disabled = value);
      type.disabled = value || !textOK(field.value);
    };
    let active, botID, row, frameTimer;
    for (const name of keys) key.append(new Option(name.replace('Arrow','Arrow '),name));

    function explain() {
      const web = row.transport === 'web';
      el('kind').textContent = kinds[row.kind] + (web ? ' · HTTPS' : row.kind === 'vnc' ? '' : ' · VNC');
      el('address').textContent = row.destination;
      modes.hidden = row.access !== 'control';
      el('note').textContent = web ?
        'Sign in on the provider’s site. End that session there, even after closing this window.' :
        control.checked ? 'Taps and text you send will control this computer. Switching apps disconnects you.' :
          'View only. Switching apps disconnects you. The screen stays out of chat history.';
      connect.textContent = web ? 'Check access' : control.checked ? 'Connect with control' : 'View screen';
    }

    function reset(reason) {
      active = null;
      clearTimeout(frameTimer);
      canvas.width = canvas.height = 0;
      el('input').hidden = el('live').hidden = link.hidden = true;
      dialog.classList.remove('live','zoomed','control');
      link.removeAttribute('href');
      el('hint').textContent = field.value = '';
      pointer.value = 'click';
      key.value = 'Enter';
      busy(true);
      done.textContent = 'Close';
      el('setup').hidden = target.disabled = connect.hidden = modes.disabled = false;
      el('title').textContent = 'Remote computer';
      view.checked = true;
      if (row) explain();
      error.textContent = reason || '';
      error.hidden = !reason;
      connect.disabled = !!reason;
      dialog.scrollTop = 0;
    }

    function dismiss() {
      active?.stop();
      if (dialog.open) dialog.close();
      target.replaceChildren();
      row = botID = undefined;
    }

    function sync() {
      if (!dialog.open) return;
      if (botID !== current().selectedID || !available() || document.hidden) return dismiss();
      active?.check();
      if (!approved(current(),botID,row,row.access)) return dismiss();
      const rows = choices();
      if (target.options.length !== rows.length || rows.some((c,i) =>
        target.options[i].value !== c.id || target.options[i].text !== c.label)) {
        target.replaceChildren(...rows.map(c => new Option(c.label,c.id)));
        target.value = row.id;
      }
      el('bot').textContent = current().bots.find(b => b.id === botID).name;
    }

    function open() {
      if (dialog.open || document.hidden || !available()) return;
      botID = current().selectedID;
      const rows = choices();
      target.replaceChildren(...rows.map(c => new Option(c.label,c.id)));
      row = rows[0];
      reset();
      dialog.showModal();
      sync();
      el('title').focus();
    }

    function zoom(value) {
      dialog.classList.toggle('zoomed',value);
      el('zoom').setAttribute('aria-pressed',String(value));
      el('zoom').textContent = value ? 'Fit screen' : 'Actual size';
      el('display').scrollTo(0,0);
    }

    const fail = (client,err) => client.stop([changed,unavailable].includes(err?.message) ? err.message : lost);
    async function render(client) {
      try {
        const png = await client.frame();
        if (!client.check()) return;
        if (png) {
          // Check IHDR before asking WebKit to allocate a bitmap.
          const head = new DataView(await png.slice(0,24).arrayBuffer());
          if (!client.check()) return;
          if (head.getUint32(0) !== 0x89504e47 || head.getUint32(12) !== 0x49484452 ||
              head.getUint32(16) !== canvas.width || head.getUint32(20) !== canvas.height) throw Error(lost);
          const image = await createImageBitmap(png);
          try {
            if (!client.check()) return;
            if (image.width !== canvas.width || image.height !== canvas.height) throw Error(lost);
            canvas.getContext('2d').drawImage(image,0,0);
          } finally { image.close(); }
          if (el('live').hidden) {
            el('setup').hidden = true;
            el('live').hidden = false;
            dialog.classList.add('live');
            dialog.scrollTop = 0;
            done.textContent = 'Disconnect';
            done.focus({preventScroll:true});
            zoom(false);
            el('input').hidden = !dialog.classList.contains('control');
            busy(el('input').hidden);
            el('hint').textContent = 'Switching apps disconnects this session.';
          }
        }
        frameTimer = setTimeout(() => render(client),png ? 120 : 40);
      } catch (err) { fail(client,err); }
    }

    connect.onclick = async () => {
      if (active || !dialog.open || document.hidden) return;
      const mode = row.transport === 'web' ? 'open' : control.checked ? 'control' : 'view';
      const client = session(request,botID,row,mode,current,reset);
      active = client;
      target.disabled = modes.disabled = connect.disabled = true;
      connect.textContent = mode === 'open' ? 'Checking access…' : 'Connecting…';
      done.textContent = 'Cancel';
      try {
        const reply = await client.connect();
        if (!client.check()) return;
        if (mode === 'open') {
          link.href = reply.url;
          link.hidden = false;
          connect.hidden = true;
          done.textContent = 'Close';
          link.focus();
          return;
        }
        canvas.width = reply.width;
        canvas.height = reply.height;
        el('title').textContent = row.label;
        el('status').textContent = mode === 'control' ? 'Control' : 'View only';
        el('time').textContent = 'Until ' + new Date(reply.expiresAt * 1000).toLocaleTimeString('en-US',
          {hour:'numeric',minute:'2-digit'});
        dialog.classList.toggle('control',mode === 'control');
        render(client);
      } catch (err) { fail(client,err); }
    };

    async function input(packet) {
      if (el('input').hidden || !active || field.disabled || document.hidden) return;
      const client = active;
      busy(true);
      el('hint').textContent = 'Sending…';
      try {
        if (!await client.input(packet)) {
          if (client.check()) {
            busy(false);
            el('hint').textContent = 'Input was not sent.';
          }
          return;
        }
        if (packet.action === 'text') field.value = '';
        el('hint').textContent = 'Input sent.';
        busy(false);
      } catch (err) { fail(client,err); }
    }
    function tap(event,action) {
      const pos = point(canvas.getBoundingClientRect(),canvas.width,canvas.height,event.clientX,event.clientY);
      if (pos) input({action,...pos});
    }
    canvas.onclick = event => tap(event,pointer.value);
    canvas.oncontextmenu = event => { event.preventDefault(); tap(event,'rightClick'); };
    el('press').onclick = () => { if (keys.includes(key.value)) input({action:'key',key:key.value}); };
    type.onclick = () => { if (textOK(field.value)) input({action:'text',text:field.value}); };
    field.oninput = () => {
      type.disabled = !textOK(field.value);
      el('hint').textContent = type.disabled && field.value ? 'Use up to 120 printable ASCII characters.' : '';
    };
    field.onkeydown = event => {
      if (event.key === 'Enter' && !event.isComposing && !event.repeat) {
        event.preventDefault();
        type.click();
      }
    };

    el('zoom').onclick = () => zoom(!dialog.classList.contains('zoomed'));
    target.onchange = () => {
      row = choices().find(c => c.id === target.value);
      if (!row) return dismiss();
      reset();
    };
    modes.onchange = explain;
    link.onclick = event => { if (!active?.check()) event.preventDefault(); };
    done.onclick = dismiss;
    dialog.oncancel = event => { event.preventDefault(); dismiss(); };
    dialog.onclose = () => { if (!dialog.open) dismiss(); };
    window.addEventListener('pagehide',dismiss);
    document.addEventListener('visibilitychange',() => { if (document.hidden) dismiss(); });
    return {open, sync, dismiss, available};
  }

  return {targets, approved, point, transport, session, sheet};
})();

if (typeof module === 'object' && module.exports) module.exports = phoneComputer;

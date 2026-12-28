'use strict';

// Keep unsent text in this tab and conversation only. The session itself uses
// localStorage, so an unavailable draft store must not block task updates.
const draftKey = key + ':drafts';
let phoneDrafts = {};
try {
  phoneDrafts = JSON.parse(sessionStorage.getItem(draftKey)) || {};
} catch { /* A private tab may not expose storage. */ }
function savePhoneDrafts(next) {
  phoneDrafts = next;
  try {
    sessionStorage.setItem(draftKey, JSON.stringify(next));
  } catch { /* Continue in memory. */ }
}

function phoneSchedule(thread) {
  const task = thread ? get(thread) : scheduled()[0];
  let link = btn('page:tasks',icon('layers',16)+'查看跟进任务','upcoming');
  if (task) {
    const at = !task.paused && !task.done && task.next ? when(task.next) : running(task);
    link = btn('detail:'+task.id, icon('clock',16)+'<span>'+at+' · '+title(task)+'</span>', 'upcoming');
  }
  return '<div class="schedule">'+link+btn('simulate',icon('skip',16)+'推进演示')+'</div>';
}
function phoneGuide() {
  return '<h3>添加到主屏幕</h3><p>在 Safari 里点“分享”，选择“添加到主屏幕”。以后从同一入口打开，进度只保存在本机，不与 Mac 同步。</p>' +
    (window.isSecureContext ? '' : '<p>通过局域网打开时，请保持手机与 Mac 在同一网络，并让 Mac 继续提供此页面。</p>');
}

// Some Safari versions use the rows attribute even after a line wraps.
function fitComposer() {
  const input = $('.compose textarea');
  if (!input || CSS.supports('field-sizing','content')) return;
  input.style.height = 'auto';
  input.style.height = input.scrollHeight + 'px';
}

function fitPhone() {
  const viewport = window.visualViewport;
  if (!viewport || Math.abs(viewport.scale - 1) > .01) return; // Preserve pinch zoom.
  const stream = $('#phone .stream');
  const follow = stream && stream.scrollHeight - stream.clientHeight - stream.scrollTop < 45;
  const style = document.body.style;
  const resized = style.getPropertyValue('--visible-height') !== viewport.height+'px';
  style.setProperty('--visible-height', viewport.height+'px');
  style.setProperty('--visible-top', viewport.offsetTop+'px');
  document.body.classList.toggle('typing', innerHeight - viewport.height > 100);
  if (follow && side.phone.page === 'chat') stream.scrollTop = stream.scrollHeight;

  const field = document.activeElement;
  if (resized && sheet.contains(field) && field.matches('input,textarea')) {
    field.scrollIntoView({block:'nearest'});
  }
}

document.addEventListener('DOMContentLoaded', () => {
  fitPhone();
  document.addEventListener('input', event => {
    if (event.target.matches('.compose textarea')) fitComposer();
  });
  window.addEventListener('resize', fitComposer);
  window.visualViewport?.addEventListener('resize', fitPhone);
  window.visualViewport?.addEventListener('scroll', fitPhone);
  window.addEventListener('pageshow', () => {
    resume();
    fitPhone();
  });
  // The HTTP LAN share opens without a worker. Scope the secure-origin
  // cache to the standalone entry point, leaving the preview untouched.
  if (location.protocol !== 'file:' && isSecureContext && 'serviceWorker' in navigator) {
    navigator.serviceWorker.register('phone-sw.js', {scope:'./phone.html'})
      .catch(() => { /* The online shell remains usable. */ });
  }
});

'use strict';

// Keep the mobile shell and the legacy migration fixture together across upgrades.
const prefix = 'proactive-phone:' + self.registration.scope + ':';
const revision = prefix + 'bots-22';
const shell = [
  'phone.html', 'phone.webmanifest', 'phone.css', 'phone.js', 'phone-projects.js', 'apple-touch-icon.png', 'work-sample.js'
].map(path => new URL(path, self.location.href).href);

self.addEventListener('install', event => {
  event.waitUntil(caches.open(revision).then(cache => cache.addAll(shell)));
});
self.addEventListener('activate', event => {
  event.waitUntil(caches.keys().then(keys => Promise.all(
    keys.filter(key => key.startsWith(prefix) && key !== revision).map(key => caches.delete(key))
  )));
});
self.addEventListener('fetch', event => {
  const {request} = event;
  if (request.method !== 'GET' || !shell.includes(request.url)) return;
  event.respondWith(caches.match(request, {cacheName:revision}).then(hit => hit || fetch(request)));
});

'use strict';

// Version the shell as a unit. Bump the revision when any of its assets change.
const prefix = 'proactive-phone:' + self.registration.scope + ':';
const revision = prefix + '1';
const shell = [
  'phone.html', 'phone.webmanifest', 'phone.css', 'phone.js', 'apple-touch-icon.png',
  'style.css', 'icons.js', 'session.js', 'app.js', 'milo.webp', 'tokyo.webp'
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
  const request = event.request;
  if (request.method !== 'GET' || !shell.includes(request.url)) return;
  event.respondWith(caches.match(request, {cacheName:revision}).then(hit => hit || fetch(request)));
});

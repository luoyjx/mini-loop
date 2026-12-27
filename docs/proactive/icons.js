// Small line icons on a common 24-point grid, shared by both device previews.
const paths = {
  devices: '<rect x="2" y="4" width="15" height="12" rx="2"/><path d="M9 16v4m-4 0h7"/><rect x="15" y="9" width="7" height="12" rx="1.5" fill="var(--surface)"/>',
  mac: '<rect x="2" y="3.5" width="20" height="14" rx="2.5"/><path d="M12 18v3m-5 0h10"/>',
  phone: '<rect x="5.5" y="2" width="13" height="20" rx="3"/><path d="M11 19.3h2"/>',
  reset: '<path d="M3 10a9 9 0 1 1 .6 6M3 4v6h6"/>',
  book: '<path d="M12 6Q8 3 2 5v14q6-2 10 1 4-3 10-1V5q-6-2-10 1v14"/>',
  link: '<path d="M9 16H7a5 5 0 1 1 0-10h2m6 10h2a5 5 0 1 0 0-10h-2M8 11h8"/>',
  moon: '<path d="M20.8 14.3A9.2 9.2 0 0 1 9.7 3.2 9.2 9.2 0 1 0 20.8 14.3Z"/>',
  sun: '<circle cx="12" cy="12" r="4.5"/><path d="M12 1.5v2m0 17v2M1.5 12h2m17 0h2M4.6 4.6 6 6m12 12 1.4 1.4M4.6 19.4 6 18M18 6l1.4-1.4"/>',
  sidebar: '<rect x="2" y="4" width="20" height="16" rx="3"/><path d="M9 4v16M5 8h1m-1 3h1"/>',
  search: '<circle cx="10.5" cy="10.5" r="7"/><path d="m16 16 5 5"/>',
  tray: '<path d="M2 13 5 5a2 2 0 0 1 2-1h10a2 2 0 0 1 2 1l3 8v5q0 2-2 2H4q-2 0-2-2ZM2 13h6l1.5 3h5l1.5-3h6"/>',
  clock: '<circle cx="12" cy="12" r="9.3"/><path d="M12 6v6l4 2.5"/>',
  pen: '<path d="M12 4H5q-2 0-2 2v13q0 2 2 2h13q2 0 2-2v-7M9 15l1-4L18.4 2.6q1-1 2 0l1 1q1 1 0 2L13 14z"/>',
  send: '<path d="m21 3-7 18-3.5-7.5L3 10zM10.5 13.5 21 3"/>',
  radar: '<circle cx="12" cy="12" r="9.5"/><path d="M17.2 11A5.3 5.3 0 1 1 13 6.8M12 12l6.5-6.5"/><circle cx="12" cy="12" r="1.3"/>',
  activity: '<path d="M2 12h5l3-9 4 18 3-9h5"/>',
  user: '<circle cx="12" cy="7.5" r="4.5"/><path d="M3.8 21a8.2 7 0 0 1 16.4 0Z"/>',
  gear: '<path d="m9.7 2.5-.6 2.1-2 .9-2.2-.9-2.2 3.8L4.4 10v4l-1.7 1.6 2.2 3.8 2.2-.9 2 .9.6 2.1h4.6l.6-2.1 2-.9 2.2.9 2.2-3.8-1.7-1.6v-4l1.7-1.6-2.2-3.8-2.2.9-2-.9-.6-2.1Z"/><circle cx="12" cy="12" r="3.4"/>',
  plus: '<path d="M5 12h14M12 5v14"/>',
  close: '<path d="m6 6 12 12M6 18 18 6"/>',
  next: '<path d="m9 5 7 7-7 7"/>',
  back: '<path d="m15 5-7 7 7 7"/>',
  down: '<path d="m6 9 6 6 6-6"/>',
  filter: '<path d="M3 6h18M6 12h12M9.5 18h5"/>',
  pause: '<path d="M8 5v14m8-14v14" stroke-width="3.5"/>',
  play: '<path d="M7 4v16l12-8Z" fill="currentColor"/>',
  mail: '<rect x="2" y="4.5" width="20" height="15" rx="3"/><path d="m3 6 7.5 6a2.4 2.4 0 0 0 3 0L21 6"/>',
  database: '<ellipse cx="12" cy="5.7" rx="8" ry="3.2"/><path d="M4 6v12c0 4.6 16 4.6 16 0V6M4 12c0 4.6 16 4.6 16 0"/>',
  workflow: '<rect x="3" y="3" width="7" height="7" rx="2"/><rect x="14" y="14" width="7" height="7" rx="2"/><path d="M6.5 10v4a3.5 3.5 0 0 0 3.5 3.5h4M17.5 11V4m-3.5 3.5h7"/>',
  done: '<circle cx="12" cy="12" r="9.2"/><path d="m8 12 2.7 2.7L16 9"/>',
  check: '<path d="m4 12 5 5L20 6"/>',
  shield: '<path d="M12 2c3 2 6 3 8 3v6c0 5.5-3 8.5-8 11-5-2.5-8-5.5-8-11V5q4.5-.8 8-3Z"/><path d="m8.7 12 2.2 2.2 4.4-4.4"/>',
  history: '<path d="M3 11a9 9 0 1 1 1.5 6M3 5v6h6m3-4v5l3.5 2"/>',
  calendar: '<rect x="3" y="5" width="18" height="16" rx="3"/><path d="M7.5 3v4m9-4v4M3 10h18"/>',
  bell: '<path d="M9 20a3.5 3.5 0 0 0 6 0M5 10a7 7 0 1 1 14 0c0 5 3 6 2 7H3c-1-1 2-2 2-7Z"/>',
  eye: '<path d="M2 12s3.3-7 10-7 10 7 10 7-3.3 7-10 7S2 12 2 12Z"/><circle cx="12" cy="12" r="3"/>',
};
function icon(name, size = 20) {
  return `<svg aria-hidden="true" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none"
    stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">${paths[name]}</svg>`;
}
document.querySelectorAll('[data-icon]').forEach(el => el.outerHTML = icon(el.dataset.icon));

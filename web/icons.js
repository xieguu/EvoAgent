const paths={
 flow:'<rect x="8" y="2" width="8" height="5" rx="1.3"/><path d="M12 7v5m-7 5v-5h14v5"/><rect x="2" y="17" width="6" height="5" rx="1.3"/><rect x="16" y="17" width="6" height="5" rx="1.3"/>',
 grid:'<rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/>',
 control:'<rect x="3" y="5" width="18" height="14" rx="3"/><path d="m8 9 3 3-3 3m5 0h3"/>',
 memory:'<ellipse cx="12" cy="6" rx="8" ry="3"/><path d="M4 6v6c0 4 16 4 16 0V6M4 12v6c0 4 16 4 16 0v-6"/>',
 logs:'<rect x="4" y="3" width="16" height="18" rx="2"/><path d="M8 8h8M8 12h8M8 16h5"/>',
 cost:'<path d="M3 3v17h18M6 15l5-6 4 3 5-7"/>',settings:'<path d="M4 6h16M4 12h16M4 18h16"/><circle fill="currentColor" cx="9" cy="6" r="2"/><circle fill="currentColor" cx="15" cy="12" r="2"/><circle fill="currentColor" cx="10" cy="18" r="2"/>',
 team:'<circle cx="9" cy="8" r="3"/><path d="M3 19v-2a6 6 0 0 1 12 0v2m0-14a3 3 0 0 1 0 6m2 2a5 5 0 0 1 4 5"/>',
 run:'<path d="M3 12h4l3-7 4 14 3-7h4"/>',rocket:'<path d="M14 5c3-2 5-2 7-2 0 3 0 5-2 8l-5 5-6-6 6-5Zm-5 6-4 1-2 4 6-1m4 0-1 5 4-2 1-5M6 17l-2 3"/><circle cx="16" cy="8" r="1.6"/>',
 box:'<path d="m12 2 9 5-9 5-9-5 9-5Zm-9 5v10l9 5 9-5V7m-9 5v10"/>', usd:'<circle cx="12" cy="12" r="9"/><path d="M15 8c-5-2-8 2-4 4l2 1c4 2 0 5-4 3m3-11v14"/>',
 clock:'<circle cx="12" cy="12" r="9"/><path d="M12 6v6l4 2"/>',cycle:'<path d="M4 10a8 8 0 0 1 14-5l2 3m0-5v5h-5M20 14a8 8 0 0 1-14 5l-2-3m0 5v-5h5"/>',
 send:'<path d="m3 10 18-7-6 18-3-8-9-3Zm9 3 9-10"/>',close:'<path d="m6 6 12 12M18 6 6 18"/>',compass:'<circle cx="12" cy="12" r="9"/><path d="m8 16 3-6 5-2-3 6-5 2Z"/>', pause:'<path d="M8 5v14m8-14v14"/>',play:'<path d="m7 4 13 8-13 8V4Z"/>',stop:'<rect x="5" y="5" width="14" height="14" rx="2"/>',download:'<path d="M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4"/>'};
function ico(k){return '<svg class="ico" aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">'+(paths[k]||paths.grid)+'</svg>'}

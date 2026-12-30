// Regenerate the small local sprite from the locked Lucide distribution.
const fs = require('node:fs');
const path = require('node:path');
const root = path.join(__dirname, 'node_modules/lucide-static');
const icons = ['git-pull-request', 'key-round', 'log-out', 'refresh-cw', 'shield-check',
  'check', 'arrow-left', 'plus', 'trash-2', 'rotate-ccw', 'x', 'send', 'git-branch', 'circle-alert'];
const license = fs.readFileSync(path.join(root, 'LICENSE'), 'utf8');
const symbols = icons.map(name => {
  const svg = fs.readFileSync(path.join(root, 'icons', name + '.svg'), 'utf8');
  const body = svg.slice(svg.indexOf('>', svg.indexOf('<svg')) + 1, svg.indexOf('</svg>'));
  return `<symbol id="${name}" viewBox="0 0 24 24">${body}</symbol>`;
});
fs.writeFileSync(path.join(__dirname, '../../src/web/icons.svg'),
  `<svg xmlns="http://www.w3.org/2000/svg">\n<!-- ${license.replaceAll('--', '—')} -->\n${symbols.join('\n')}\n</svg>\n`);

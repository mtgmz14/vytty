'use strict';
// Each theme defines the UI palette and the matching terminal palette.
// ui: bg (app), panel (sidebar/tabs), surface (inputs/cards), border, text,
//     muted, accent, accentText, danger, ok, warn.
window.VYTTY_THEMES = (() => {
  const t = (name, dark, ui, term) => ({ name, dark, ui, term });
  return {
    // Calm, low-saturation themes made for the minimal interface style.
    graphite: t('Graphite', true,
      { bg: '#161617', panel: '#1b1b1d', surface: '#222225', border: '#2c2c30', text: '#d6d6d6', muted: '#85858b', accent: '#7f9cc0', accentText: '#101010', danger: '#e06c6c', ok: '#7fb37f', warn: '#d6b06a' },
      { background: '#161617', foreground: '#d4d4d4', cursor: '#d4d4d4', cursorAccent: '#161617', selectionBackground: '#4a4f5866',
        black: '#222225', red: '#d77a7a', green: '#93b77f', yellow: '#d2b36f', blue: '#7f9cc0', magenta: '#b394c6', cyan: '#79b3b3', white: '#c8c8c8',
        brightBlack: '#5c5c63', brightRed: '#e89090', brightGreen: '#a9cc94', brightYellow: '#e3c788', brightBlue: '#9bb5d6', brightMagenta: '#c7abd8', brightCyan: '#94c9c9', brightWhite: '#eeeeee' }),
    paper: t('Paper', false,
      { bg: '#f6f5f1', panel: '#efede7', surface: '#fbfaf7', border: '#dedbd2', text: '#232220', muted: '#77736b', accent: '#3c5a7a', accentText: '#ffffff', danger: '#b3423a', ok: '#4a7d3a', warn: '#9a6b12' },
      { background: '#fbfaf7', foreground: '#2b2a27', cursor: '#2b2a27', cursorAccent: '#fbfaf7', selectionBackground: '#3c5a7a33',
        black: '#2b2a27', red: '#b3423a', green: '#4a7d3a', yellow: '#8f6a10', blue: '#3c5a7a', magenta: '#7d4f86', cyan: '#2f7173', white: '#8b877d',
        brightBlack: '#77736b', brightRed: '#c85a51', brightGreen: '#5d9349', brightYellow: '#a8801e', brightBlue: '#4f7096', brightMagenta: '#94649d', brightCyan: '#3c8a8c', brightWhite: '#5f5b53' }),
    'mono-dark': t('Mono Dark', true,
      { bg: '#0c0c0c', panel: '#111111', surface: '#181818', border: '#262626', text: '#d9d9d9', muted: '#808080', accent: '#e6e6e6', accentText: '#0c0c0c', danger: '#e57373', ok: '#9ccc65', warn: '#e0c068' },
      { background: '#0c0c0c', foreground: '#d0d0d0', cursor: '#e6e6e6', cursorAccent: '#0c0c0c', selectionBackground: '#ffffff30',
        black: '#1c1c1c', red: '#d27070', green: '#8fbf76', yellow: '#cfb06a', blue: '#7f9fc6', magenta: '#b08fc4', cyan: '#78b7b1', white: '#c0c0c0',
        brightBlack: '#5a5a5a', brightRed: '#e48a8a', brightGreen: '#a6d18f', brightYellow: '#e0c585', brightBlue: '#9ab6d8', brightMagenta: '#c5a7d6', brightCyan: '#93cbc6', brightWhite: '#f0f0f0' }),
    'mono-light': t('Mono Light', false,
      { bg: '#ffffff', panel: '#f7f7f7', surface: '#ffffff', border: '#e3e3e3', text: '#1a1a1a', muted: '#707070', accent: '#1a1a1a', accentText: '#ffffff', danger: '#c0392b', ok: '#2e7d32', warn: '#9a6700' },
      { background: '#ffffff', foreground: '#1a1a1a', cursor: '#1a1a1a', cursorAccent: '#ffffff', selectionBackground: '#1a1a1a22',
        black: '#1a1a1a', red: '#c0392b', green: '#2e7d32', yellow: '#9a6700', blue: '#2457a6', magenta: '#8e3a9a', cyan: '#1f7a7a', white: '#8c8c8c',
        brightBlack: '#6b6b6b', brightRed: '#d6463a', brightGreen: '#3d9142', brightYellow: '#b07c10', brightBlue: '#3a6ec0', brightMagenta: '#a24fae', brightCyan: '#2b9090', brightWhite: '#4d4d4d' }),
    classic: t('Classic', false,
      { bg: '#f0f0f0', panel: '#e9e9e9', surface: '#ffffff', border: '#cfcfcf', text: '#1b1b1b', muted: '#6b6b6b', accent: '#2a64b8', accentText: '#ffffff', danger: '#c42b1c', ok: '#107c10', warn: '#9d5d00' },
      { background: '#000000', foreground: '#c0c0c0', cursor: '#c0c0c0', cursorAccent: '#000000', selectionBackground: '#ffffff40',
        black: '#000000', red: '#c50f1f', green: '#13a10e', yellow: '#c19c00', blue: '#3b78ff', magenta: '#881798', cyan: '#3a96dd', white: '#cccccc',
        brightBlack: '#767676', brightRed: '#e74856', brightGreen: '#16c60c', brightYellow: '#f9f1a5', brightBlue: '#61a0ff', brightMagenta: '#b4009e', brightCyan: '#61d6d6', brightWhite: '#f2f2f2' }),
    amber: t('Amber', true,
      { bg: '#0b0803', panel: '#120d05', surface: '#1a1308', border: '#2b200d', text: '#ffb000', muted: '#a2741c', accent: '#ffb000', accentText: '#0b0803', danger: '#ff6a3d', ok: '#ffcc4d', warn: '#ffd27a' },
      { background: '#0b0803', foreground: '#ffb000', cursor: '#ffb000', cursorAccent: '#0b0803', selectionBackground: '#ffb00040',
        black: '#1a1308', red: '#ff7a45', green: '#ffc04d', yellow: '#ffd27a', blue: '#d98e1f', magenta: '#e6a03a', cyan: '#ffcf73', white: '#ffd9a0',
        brightBlack: '#7a5a18', brightRed: '#ff9a6b', brightGreen: '#ffd27a', brightYellow: '#ffe2a8', brightBlue: '#f0a840', brightMagenta: '#f5b85c', brightCyan: '#ffe0a0', brightWhite: '#fff0d0' }),
    'vytty-dark': t('Vytty Dark', true,
      { bg: '#0f1117', panel: '#151822', surface: '#1c2030', border: '#262b3d', text: '#d8dcea', muted: '#7d849c', accent: '#6c8cff', accentText: '#ffffff', danger: '#ff6b7a', ok: '#4fd18b', warn: '#f5c46b' },
      { background: '#0f1117', foreground: '#d8dcea', cursor: '#6c8cff', cursorAccent: '#0f1117', selectionBackground: '#6c8cff55',
        black: '#1c2030', red: '#ff6b7a', green: '#4fd18b', yellow: '#f5c46b', blue: '#6c8cff', magenta: '#c792ea', cyan: '#5fd4e8', white: '#d8dcea',
        brightBlack: '#5b6278', brightRed: '#ff8a96', brightGreen: '#7ee2a8', brightYellow: '#ffd98e', brightBlue: '#94abff', brightMagenta: '#dcb2f5', brightCyan: '#8be6f3', brightWhite: '#ffffff' }),
    'vytty-light': t('Vytty Light', false,
      { bg: '#f7f8fb', panel: '#eef0f6', surface: '#ffffff', border: '#dde1ec', text: '#1f2433', muted: '#6b7289', accent: '#3d5afe', accentText: '#ffffff', danger: '#d92d45', ok: '#1f9d55', warn: '#b7791f' },
      { background: '#fbfbfd', foreground: '#1f2433', cursor: '#3d5afe', cursorAccent: '#ffffff', selectionBackground: '#3d5afe33',
        black: '#1f2433', red: '#d92d45', green: '#1f9d55', yellow: '#a86400', blue: '#3d5afe', magenta: '#9c27b0', cyan: '#00838f', white: '#c9cedb',
        brightBlack: '#6b7289', brightRed: '#ef4f64', brightGreen: '#2fb36b', brightYellow: '#c98a1b', brightBlue: '#5c76ff', brightMagenta: '#b44fc8', brightCyan: '#0aa2b0', brightWhite: '#ffffff' }),
    dracula: t('Dracula', true,
      { bg: '#21222c', panel: '#282a36', surface: '#303241', border: '#3a3d4f', text: '#f8f8f2', muted: '#8a8fb0', accent: '#bd93f9', accentText: '#21222c', danger: '#ff5555', ok: '#50fa7b', warn: '#f1fa8c' },
      { background: '#21222c', foreground: '#f8f8f2', cursor: '#f8f8f2', cursorAccent: '#21222c', selectionBackground: '#44475a',
        black: '#21222c', red: '#ff5555', green: '#50fa7b', yellow: '#f1fa8c', blue: '#bd93f9', magenta: '#ff79c6', cyan: '#8be9fd', white: '#f8f8f2',
        brightBlack: '#6272a4', brightRed: '#ff6e6e', brightGreen: '#69ff94', brightYellow: '#ffffa5', brightBlue: '#d6acff', brightMagenta: '#ff92df', brightCyan: '#a4ffff', brightWhite: '#ffffff' }),
    nord: t('Nord', true,
      { bg: '#2b303b', panel: '#2e3440', surface: '#3b4252', border: '#434c5e', text: '#e5e9f0', muted: '#8f9bb3', accent: '#88c0d0', accentText: '#2e3440', danger: '#bf616a', ok: '#a3be8c', warn: '#ebcb8b' },
      { background: '#2b303b', foreground: '#d8dee9', cursor: '#d8dee9', cursorAccent: '#2e3440', selectionBackground: '#434c5ecc',
        black: '#3b4252', red: '#bf616a', green: '#a3be8c', yellow: '#ebcb8b', blue: '#81a1c1', magenta: '#b48ead', cyan: '#88c0d0', white: '#e5e9f0',
        brightBlack: '#4c566a', brightRed: '#d27b83', brightGreen: '#b5cf9e', brightYellow: '#f0d59c', brightBlue: '#94b2d2', brightMagenta: '#c3a0bc', brightCyan: '#8fbcbb', brightWhite: '#eceff4' }),
    'tokyo-night': t('Tokyo Night', true,
      { bg: '#16161e', panel: '#1a1b26', surface: '#222436', border: '#2a2c41', text: '#c0caf5', muted: '#737aa2', accent: '#7aa2f7', accentText: '#16161e', danger: '#f7768e', ok: '#9ece6a', warn: '#e0af68' },
      { background: '#16161e', foreground: '#c0caf5', cursor: '#c0caf5', cursorAccent: '#16161e', selectionBackground: '#33467c',
        black: '#15161e', red: '#f7768e', green: '#9ece6a', yellow: '#e0af68', blue: '#7aa2f7', magenta: '#bb9af7', cyan: '#7dcfff', white: '#a9b1d6',
        brightBlack: '#414868', brightRed: '#ff899d', brightGreen: '#afd67a', brightYellow: '#e9c582', brightBlue: '#8db0ff', brightMagenta: '#c7a9ff', brightCyan: '#a4daff', brightWhite: '#c0caf5' }),
    'catppuccin-mocha': t('Catppuccin Mocha', true,
      { bg: '#181825', panel: '#1e1e2e', surface: '#262637', border: '#313244', text: '#cdd6f4', muted: '#7f849c', accent: '#cba6f7', accentText: '#1e1e2e', danger: '#f38ba8', ok: '#a6e3a1', warn: '#f9e2af' },
      { background: '#181825', foreground: '#cdd6f4', cursor: '#f5e0dc', cursorAccent: '#181825', selectionBackground: '#585b7066',
        black: '#45475a', red: '#f38ba8', green: '#a6e3a1', yellow: '#f9e2af', blue: '#89b4fa', magenta: '#f5c2e7', cyan: '#94e2d5', white: '#bac2de',
        brightBlack: '#585b70', brightRed: '#f38ba8', brightGreen: '#a6e3a1', brightYellow: '#f9e2af', brightBlue: '#89b4fa', brightMagenta: '#f5c2e7', brightCyan: '#94e2d5', brightWhite: '#a6adc8' }),
    'gruvbox-dark': t('Gruvbox Dark', true,
      { bg: '#1d2021', panel: '#282828', surface: '#32302f', border: '#3c3836', text: '#ebdbb2', muted: '#928374', accent: '#fabd2f', accentText: '#282828', danger: '#fb4934', ok: '#b8bb26', warn: '#fabd2f' },
      { background: '#1d2021', foreground: '#ebdbb2', cursor: '#ebdbb2', cursorAccent: '#1d2021', selectionBackground: '#504945',
        black: '#282828', red: '#cc241d', green: '#98971a', yellow: '#d79921', blue: '#458588', magenta: '#b16286', cyan: '#689d6a', white: '#a89984',
        brightBlack: '#928374', brightRed: '#fb4934', brightGreen: '#b8bb26', brightYellow: '#fabd2f', brightBlue: '#83a598', brightMagenta: '#d3869b', brightCyan: '#8ec07c', brightWhite: '#ebdbb2' }),
    'solarized-dark': t('Solarized Dark', true,
      { bg: '#002b36', panel: '#04313c', surface: '#073642', border: '#0d4250', text: '#eee8d5', muted: '#839496', accent: '#268bd2', accentText: '#fdf6e3', danger: '#dc322f', ok: '#859900', warn: '#b58900' },
      { background: '#002b36', foreground: '#93a1a1', cursor: '#93a1a1', cursorAccent: '#002b36', selectionBackground: '#073642',
        black: '#073642', red: '#dc322f', green: '#859900', yellow: '#b58900', blue: '#268bd2', magenta: '#d33682', cyan: '#2aa198', white: '#eee8d5',
        brightBlack: '#586e75', brightRed: '#cb4b16', brightGreen: '#9fb500', brightYellow: '#d2a000', brightBlue: '#5aa7e6', brightMagenta: '#6c71c4', brightCyan: '#3cc2b7', brightWhite: '#fdf6e3' }),
    'solarized-light': t('Solarized Light', false,
      { bg: '#fdf6e3', panel: '#f4eed9', surface: '#fffbef', border: '#e4dcc3', text: '#3b4a4f', muted: '#839496', accent: '#268bd2', accentText: '#fdf6e3', danger: '#dc322f', ok: '#859900', warn: '#b58900' },
      { background: '#fdf6e3', foreground: '#586e75', cursor: '#586e75', cursorAccent: '#fdf6e3', selectionBackground: '#eee8d5',
        black: '#073642', red: '#dc322f', green: '#859900', yellow: '#b58900', blue: '#268bd2', magenta: '#d33682', cyan: '#2aa198', white: '#93a1a1',
        brightBlack: '#657b83', brightRed: '#cb4b16', brightGreen: '#6f8000', brightYellow: '#9a7400', brightBlue: '#1f74b0', brightMagenta: '#6c71c4', brightCyan: '#23867e', brightWhite: '#002b36' }),
    monokai: t('Monokai', true,
      { bg: '#1e1f1c', panel: '#272822', surface: '#31322b', border: '#3e3d32', text: '#f8f8f2', muted: '#90908a', accent: '#a6e22e', accentText: '#272822', danger: '#f92672', ok: '#a6e22e', warn: '#e6db74' },
      { background: '#1e1f1c', foreground: '#f8f8f2', cursor: '#f8f8f0', cursorAccent: '#1e1f1c', selectionBackground: '#49483e',
        black: '#272822', red: '#f92672', green: '#a6e22e', yellow: '#e6db74', blue: '#66d9ef', magenta: '#ae81ff', cyan: '#a1efe4', white: '#f8f8f2',
        brightBlack: '#75715e', brightRed: '#ff5c95', brightGreen: '#bef264', brightYellow: '#f4ec9c', brightBlue: '#8ae4f5', brightMagenta: '#c4a3ff', brightCyan: '#c1f7ef', brightWhite: '#f9f8f5' }),
    'one-dark': t('One Dark', true,
      { bg: '#1e2127', panel: '#21252b', surface: '#282c34', border: '#323842', text: '#dcdfe4', muted: '#7f848e', accent: '#61afef', accentText: '#1e2127', danger: '#e06c75', ok: '#98c379', warn: '#e5c07b' },
      { background: '#1e2127', foreground: '#dcdfe4', cursor: '#528bff', cursorAccent: '#1e2127', selectionBackground: '#3e4451',
        black: '#282c34', red: '#e06c75', green: '#98c379', yellow: '#e5c07b', blue: '#61afef', magenta: '#c678dd', cyan: '#56b6c2', white: '#dcdfe4',
        brightBlack: '#5c6370', brightRed: '#ef8a92', brightGreen: '#b0d794', brightYellow: '#f0d197', brightBlue: '#82c1f5', brightMagenta: '#d496e8', brightCyan: '#74c9d4', brightWhite: '#ffffff' }),
    'green-phosphor': t('Green Phosphor', true,
      { bg: '#050a05', panel: '#081108', surface: '#0d1a0d', border: '#143014', text: '#8cff8c', muted: '#4c8f4c', accent: '#33ff66', accentText: '#041004', danger: '#ff5f5f', ok: '#33ff66', warn: '#e8ff5f' },
      { background: '#050a05', foreground: '#7dff7d', cursor: '#33ff66', cursorAccent: '#050a05', selectionBackground: '#1f4d1f',
        black: '#0d1a0d', red: '#ff5f5f', green: '#33ff66', yellow: '#e8ff5f', blue: '#5fd7ff', magenta: '#d787ff', cyan: '#5fffd7', white: '#b8ffb8',
        brightBlack: '#3b6e3b', brightRed: '#ff8787', brightGreen: '#87ff87', brightYellow: '#f5ff87', brightBlue: '#87e1ff', brightMagenta: '#e1afff', brightCyan: '#87ffe1', brightWhite: '#e0ffe0' }),
  };
})();

// Text that can be read (WCAG: 4.5:1). A theme says what its colours are; what
// is written on or with them is adjusted only as far as it takes.
window.VyttyContrast = (() => {
  const parse = (c) => {
    const h = /^#([\da-f]{3,8})$/i.exec(c || '');
    if (h) {
      const x = h[1].length < 6 ? [...h[1]].map((d) => d + d).join('') : h[1];
      return [0, 2, 4].map((i) => parseInt(x.slice(i, i + 2), 16));
    }
    const m = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)/i.exec(c || '');
    return m ? m.slice(1, 4).map(Number) : null;
  };
  const hex = (rgb) => `#${rgb.map((v) => Math.round(v).toString(16).padStart(2, '0')).join('')}`;
  const light = (rgb) => {
    const [r, g, b] = rgb.map((v) => { const x = v / 255; return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; });
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  function ratio(a, b) {
    const [x, y] = [parse(a), parse(b)];
    if (!x || !y) return 21;
    const [p, q] = [light(x), light(y)];
    return (Math.max(p, q) + 0.05) / (Math.min(p, q) + 0.05);
  }
  const mix = (a, b, share) => {
    const [x, y] = [parse(a), parse(b)];
    return x && y ? hex(x.map((v, i) => v + (y[i] - v) * share)) : a;
  };
  const on = (back, own) => (own && ratio(own, back) >= 4.5 ? own : ['#ffffff', '#101010'].sort((a, b) => ratio(b, back) - ratio(a, back))[0]);

  function readable(ui) {
    const out = { ...ui, accentText: on(ui.accent, ui.accentText), dangerText: on(ui.danger, ui.dangerText) };
    const worst = (c) => Math.min(...[ui.bg, ui.panel, ui.surface].map((b) => ratio(c, b)));
    for (let share = 0; share <= 1; share += 0.04) {
      out.muted = share ? mix(ui.muted, ui.text, share) : ui.muted;
      if (worst(out.muted) >= 4.5) break;
    }
    return out;
  }
  return { ratio, readable };
})();

'use strict';
// A worker that runs one highlighting pattern over difficult texts. A pattern
// can take for ever, and only a worker can be stopped then (highlight.js).
postMessage('ready');
onmessage = ({ data: { pattern, flags, texts } }) => {
  const re = new RegExp(pattern, flags);
  for (const t of texts) {
    re.lastIndex = 0;
    let m;
    while ((m = re.exec(t))) if (!m[0]) re.lastIndex++;
  }
  postMessage('done');
};

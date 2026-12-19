// Which object the preview draws a comment's pin on, matched as the session
// matches a declaration natively (studio_core `Session::declared_at`): the
// one written at the comment's line and column, never another on that line.
// Where either side knows only the line (a column of 0), the line must hold
// one object; of two on it, neither is guessed.

const column = (at) => (at.column > 0 ? at.column : 0);

export const pinnedTo = (objects, doc, source) => {
  const onLine = objects.filter((o) => o.declared?.file === doc && o.declared.line === source.line);
  const exact = column(source) > 0 ? onLine.filter((o) => o.declared.column === source.column) : [];
  if (exact.length > 0) return exact.length === 1 ? exact[0] : undefined;
  // Without a column on one side, the line is all there is to go by: it
  // holds this one object, or the pin stands on none (an object written
  // at another column is not this one either).
  const [only, ...more] = onLine;
  return more.length === 0 && only && (column(source) === 0 || column(only.declared) === 0) ? only : undefined;
};

// Which object the preview draws a comment's pin on, matched as the session
// matches a declaration natively (studio_core `Session::declared_at`): the
// one written at the comment's line and column, never another on that line.
// Where either side knows only the line (a column of 0), the line must hold
// one object; of two on it, neither is guessed.

const column = (at) => (at.column > 0 ? at.column : 0);

export const pinnedTo = (objects, doc, source) => {
  const written = objects.filter(
    (o) =>
      o.declared?.file === doc &&
      o.declared.line === source.line &&
      (column(o.declared) === 0 || column(source) === 0 || o.declared.column === source.column),
  );
  return written.length === 1 ? written[0] : undefined;
};

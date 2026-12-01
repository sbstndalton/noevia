// Latest-wins guard for overlapping loads. begin() numbers each request; the returned check is true
// only for the newest one, so a slow response that lands after a newer request has started is dropped
// instead of overwriting the newer state.
export function latestRequestGate() {
  let latest = 0;
  return {
    begin(): () => boolean {
      const id = ++latest;
      return () => id === latest;
    },
  };
}

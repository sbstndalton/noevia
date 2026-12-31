"use strict";
// Just enough of playwright-core for live-member.cjs: requests go out as written (no header added for them) with the cookie
// the sign-in set; pages do nothing.
exports.chromium = {
  launch: async () => ({
    newContext: async () => {
      let cookie = "";
      const send = async (method, url, { headers = {}, data } = {}) => {
        const r = await fetch(url, {
          method,
          headers: { ...headers, ...(cookie ? { cookie } : {}), ...(data ? { "content-type": "application/json" } : {}) },
          body: data && JSON.stringify(data),
        });
        cookie ||= (r.headers.getSetCookie()[0] || "").split(";")[0];
        const text = await r.text();
        return { status: () => r.status, json: async () => JSON.parse(text) };
      };
      const page = { on() {}, goto: async () => {}, locator: () => ({ first: () => ({ waitFor: async () => {} }) }), waitForTimeout: async () => {}, screenshot: async () => {} };
      return { request: { get: (url, o) => send("GET", url, o), post: (url, o) => send("POST", url, o) }, newPage: async () => page, close: async () => {} };
    },
    close: async () => {},
  }),
};

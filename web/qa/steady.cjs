'use strict';
// A press on an answer counts only after its button stood still for half a second (src/v2/lib/answer-guard.ts; the lasting answer: a second). A script presses faster
// than any hand: it brings the button into view first, waits, and only then presses.
exports.steady = async (button, ms = 700) => { await button.scrollIntoViewIfNeeded(); await button.page().waitForTimeout(ms); return button; };
/** The same, and then a press of the length a person needs: a click of no time at all is over before anything that happens to a pressed button has begun (2026-12-29: "Allow" threw
 *  every human press away, and no script saw it). */
/** One for each page and never closed: with it would go the made-up passkey of the script. */
const lines = new WeakMap();
exports.pressed = async (button, { touch = false, ms = 120, cdp } = {}) => {
  await exports.steady(button);
  if (!touch) { await button.click({ delay: ms, timeout: 5000 }); return; }
  const page = button.page(), b = await button.boundingBox();
  if (!cdp && !lines.has(page)) lines.set(page, await page.context().newCDPSession(page));
  const line = cdp ?? lines.get(page);
  await line.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x: b.x + b.width / 2, y: b.y + b.height / 2 }] });
  await page.waitForTimeout(ms);
  await line.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
};

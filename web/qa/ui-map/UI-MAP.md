# Where every button goes

Made from the public code at commit 05f48bb30 (30 December 2026): 1,432 controls in 178 files.
`ui-today.json` lists them all, `ui-map.json` gives each a place, `scan-ui.cjs` compares both
with the code. This page is the readable version. noevia.html shows the places. Pages marked
"as today" only show there what they hold, not every button.

"As today" means: the page keeps all its controls and what they do, and only gets the new look.

## The frame
| Place | What sits there |
|---|---|
| Bar | Two, see "The new front end" below. |
| Header | The logo opens her menu. Then the page's name and what she is doing. Inside a task or a code thread: Back. The strip for Pro, the engine and "something is waiting" stays, only when it has something to say. |
| Her menu | In this order: Search, Her screen, What she made, Her dreams, Her place. Then Channels, Earlier, Workspace, You, and Stop everything. |

## Chat
| Today | New place |
|---|---|
| Send, Stop, Tell Novie now, Send when Novie is done | The box. While she answers, "Tell her now", "After this" and "Stop" stand under it. |
| Attach files | The + in the box. Added files wait above it, each with an x. They stay in the place where they were added. |
| Speak instead of typing | "Talk" in the box |
| A message that waits: change, take back, put it in the box | Under that message |
| Copy, quote a message | Tap the message. Your own also offers "Make it a task". |
| Her question: Deny, Use my phone, Read to the end | On the question, above the box |
| Show earlier, jump to her question, to my message, to the end | In the talk, as today |
| Files and pictures she made: open, save | On the message, and in What she made |
| Unlock with passkey, phone or password | In the middle of the page while she is locked. Chat, Tasks, Diary, Her screen and What she made are covered. Code and Settings still open. |

## Tasks
| Today | New place |
|---|---|
| Add a task, attach, who runs it, effort, ask before changes | The box on Tasks. The choices open under it. |
| Tabs, filter, search | The page is in groups: Needs you, Ready to look at, Working, Waiting for a place, On a schedule, Done. Search is on top. |
| Schedule in plain words, pause, resume, remove, Run brief now | On a schedule |
| Inspect run, open result, preview, download, save to a Space, send an instruction | Inside the task |
| Stop, archive, unarchive, retry, important | Inside the task |
| While you were away, dismiss | On top of Tasks, only when there is something |
| What agents can use, ready-made roles | Settings > Agents and automation, and Assistants |

## Diary
| Today | New place |
|---|---|
| Day before, day after, calendar, list, search | On top of the Diary. Its search finds only the Diary, and Search in the menu never shows Diary words. |
| Edit the day's page, make the summary, on this day | Under the day |
| Files, new file, trash, import, export, sharing, storage | Diary > Files |
| Not saved: try again, put it back in the box | Under that message |

## Code
Our own fork of the T3 Code source. New thread, agent, project, Plan or Build, how much it
asks, approvals, changes, files and the terminal are all there. The old Code screen stays
until part 5, and nothing of it is dropped without my answer.

## Her menu
| Line | What it holds |
|---|---|
| Search | Talks, tasks, code, what she made, places and settings |
| Her screen | Full window, zoom, take over, give back, keyboard, paste. The older remote desktop's buttons too. |
| What she made | Everything with Open and Save |
| Her place | Her own page and the things she shows: close, make again, a step back or forward, dismiss, cover, add something |
| Channels | Each channel, New channel, filter, delete, and its specialty |
| Earlier | Older talks: search by tag, pin, rename, export, move to a project, archive, delete |
| Projects, Spaces, Assistants | As today |
| Chat with a model (now "Chat" in the everyday bar) | The older chat, as today: model picker, tools, queue, versions, context meter |
| What opens her | Passkeys, new devices, password, close all others |
| Models | Models, Get one, Who answers what, Live, the engine and its tuning, as today |
| Settings and account (in the menu behind the logo) | The same six groups as today, with search. Sign out is at the bottom. |
| Stop everything | Only while something runs |

## Decided on 30 December 2026
1. **Chat with a model** stays. Since the two bars it is "Chat" in the everyday bar.
2. **Everything,** the feed of all channels, goes. Our talk and Tasks take its place: every
   control it has must work in one of them first.
3. **Stop everything** stands at the end of her menu, only while something runs.

## What this can't show
- 258 controls have no words in the code that the scan could read. Name them in the walk.
- The scan sees that a button exists in the code, not that I can reach it. The walk shows that.
- It read the public code, not my running app.

## The new front end
**Two bars** (the owner, 30 December 2026). This stands above what is written about the bar further up.

| Where | What sits there |
|---|---|
| Everyday bar | Diary, Chat (the chat with a model), Novie, Tasks (with the number of what needs me), Code. Novie and Tasks lead to her own bar |
| Novie's own bar, on her pages | Back, Made, Chat (with her), Tasks, Screen |
| On a computer | Both at the side: Diary, Chat, Code, and under "Novie" Chat, Tasks, Made, Screen. The menu below leaves out Her screen, What she made and Chat with a model |
| Settings | No place in the bar: "Settings and account" in the menu behind the logo, under You |
| "2 things wait for you" | A small button, "2 waiting", at the end of the header. It leads to the same places as the line did |
| Her dreams | Not there yet, so no line for it |

Her pages are her talk, a channel, her tasks, what she made, her screen and her place. On a phone the menu still has Chat with a model, Her screen and What she made, too.

Its files have their places in `ui-map.json`, too. Asked on 30 December 2026; until there is an answer the first way is built, and each can still be changed:
1. **Channels** stay with the old agents, and the page says so. Or: none until they are rooms with Novie.
2. **The old agents' tasks** stand at the bottom of Tasks. Or: only in Settings.
3. **Earlier** has chats with a model and talks with Novie in one list, each marked. Or: only talks with Novie.
4. **The Diary while Novie is locked** is covered, but opens as before when her computer can't be reached. Or: always open.
5. **Make** stays one page, a line under Workspace. Or: split up.
6. **The groups in Settings** are three taps away. Or: all six in her menu.

Moved on the map, because the first place was wrong: letting in a new app (Menu > Settings > System), the page that passes on to Code (Code), saving a page (on the question), the line "things wait for you" (the header), how full a chat is (Chat in the everyday bar), Make (Workspace).

The 258 controls without words have names in `ui-map.json` now. The scan gives places to whole files: a new button in a file it knows passes by itself, so new ones are listed by hand in each pull request.

    node qa/ui-map/scan-ui.cjs .      from the web folder; it has to say PASS

Nobody adds a line under "removed" without the owner's yes, and nobody uses --write.

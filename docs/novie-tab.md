# The talk with Novie

## Noevia opens on her

`novieTab` in `GET /api/features` decides everything (`web/src/v2/shell/novie-home.ts`): with it, Noevia
opens on `#/agents`, the phone's bar is Diary, Chat, Novie, Code, Settings, and her menu holds only what
is hers plus one row for the old tasks. Without it nothing changes. What the browser remembers only keeps
places free until the server has answered. A question that failed is no answer: nothing is
remembered, and it is asked again.

**Unlocking.** "Noevia asks for your finger or face once when you open it, to unlock Novie. If it asks any
other time and you didn’t just press something, press Deny." The page asks by itself only right after it
was loaded, in view and with the focus, when her door said "not unlocked" and no question of hers waits.
After a No nothing asks by itself for an hour (a note in the browser). Otherwise there is the button.
`UNLOCK_ASKS` in `web/src/v2/data/novie-tab.ts` turns it off (`press`). "Allow once" always needs a press.

## A question of hers, seen from every page

While she asks and he is on another page (the Diary, Chat, Code, Settings), the line at the top says "Novie asks you something", never what. One press leads to her talk.
Where that comes from is one place, `web/src/v2/data/novie-mood.ts`: the open talk tells it, and until her talk was open in this window `data/novie-asks.ts` asks `/status` for it (every
20 seconds, every two minutes while she is locked, and when he comes back to the app). Locked, nothing is said. It ends when she is answered, or with the question's own time.

# The tab as a chat with her

For one account, the Agents tab is a plain chat with Novie. Off by default. With the switch off the
tab is the same as before, and for every other account the addresses below answer like ones that
don't exist and `GET /api/features` doesn't mention them.

## How it goes

Browser → Noevia's web server → `ssh` → her door → Novie, over the home network.

- The app holds **no key of hers**. Its SSH key can only say one request to a small program on her
  side, the door. The door decides what is allowed, checks the passkey itself, and answers in a fixed
  list of events. Format and examples: `rs/contracts/novie-door/examples.v1.json`.
- `ssh` gets fixed arguments: no command, no forwarding, no agent, no settings of the machine, one
  pinned host key. A message is never an argument; it goes in on stdin.
- One account, named in the settings, as an administrator, in a browser session, with the same origin
  and CSRF checks as everywhere else.
- Unlocking takes a passkey touch and lasts 12 hours in that browser. The unlock is an `HttpOnly`,
  `Secure`, `SameSite=Strict` cookie for `/api/novie-tab` and the sign-out only, tied to the session
  it was made in. Signing out gives it back to the door. Only locking and signing out take the cookie away;
  one her door no longer knows opens nothing and stays until the next unlock or its twelve hours are over.
- The same passkey signs in to the app, so his touch never signs the door's own bytes: a door that is no
  longer hers could otherwise send the app's sign-in challenge. The app's server gives the browser
  `SHA-256(label, one zero byte, the door's 32 bytes)`, picks the label from what was pressed, and builds
  the browser's options itself from five known fields. The site (`rpId`) is the app's own; if the door's
  differs, nothing is asked. After a change of the web address the door's setting has to follow.
- "Allow once" takes a touch of its own, made for that one question. "Deny" and Stop take none and
  also work when the 12 hours are over.

## Routes (`rs/bins/noevia-server/src/novie_tab.rs`)

| Route under `/api/novie-tab` | Does |
|---|---|
| `GET /log?before=` | Her live log, 100 lines a page: how many talks with him run now, and for each line when, how it ended and her own words, if she wrote any. No line says how long it took, and what she does by herself comes only when it is over and she wrote words for it. `log` in `status` is another number when what is shown has changed. Nothing here or there tells of her private time: an older door still sends lines about it, a newer one leaves out the lengths beside it, and the answer is the same as without them. The page never says that she is quiet, and shows nothing of the engine: that moves with whatever she does |
| `GET /status`, `GET /history?limit=&before=` | How she is and what runs, and in `doing` what she is up to while she isn't here; what was said |
| `GET /chats` | His talks on this page, the newest first, and which one is open: ids and times, no words |
| `GET /opening?chat=` | The first words he wrote in one of them, one line of at most 80 characters, or `null`. Opens nothing |
| `POST /new-chat`, `POST /open-chat` | A new talk (`{}`), or back to an older one (`chat`). The answer names the one that is open then; `busy` while she answers |
| `GET /choices` | How much she thinks: the level that is set, the levels there are, where it counts. `null` when her door can't tell |
| `POST /choose` | `thinking`: one of those levels. The answer is what is set then |
| `POST /unlock` | `begin`, `answer`, `lock` |
| `POST /send` | His message; the answer is an event stream like the ordinary chat's |
| `POST /stop`, `POST /approval` | Stop; `deny`, or `begin` and `answer` for `once` |
| `POST /seen` | He has seen what she wrote first, up to this `mark` |
| `POST /key` | A further device: `can`, `make`, `ask`, `wait`, `drop` on the new one, `begin`, `answer`, `refuse`, `noted` on one that opens her |
| `POST /password` | Her password: `can`, `open` on a locked page; `set`, `remove` on one a passkey has opened |
| `POST /sessions` | What is open: `list`, `close`, `close_all`, `seen`, `not_me` |

A field that is not in the format is refused before the door is asked. Refusals carry a code and
nothing else: `{"event":"error","code":"away","retry_after":null}`. `lost` means that the line broke
or never came up, `update` that the door speaks a newer version.

## A further device

Her door has its own list of the passkeys that open her. The passkeys he signs in to Noevia with are not on it. A device whose
passkey isn't there is added by one that opens her already: no password, no code that opens anything by itself, and without such a
device the only way is her machine.

1. **The new device** is signed in as him and not unlocked. On the lock screen, after unlocking came to nothing, stands "Add this
   device" below "Use my phone". `make` gives a challenge of this server (once, five minutes, for this session only), the browser makes
   a passkey, and `ask` brings it back. The server checks it with the code of Noevia's own passkeys (challenge, origin, site, the
   person was checked) and hands her door the id and the public key that **it** read from the registration. A public key that a page
   names is refused. The answer holds six digits; no other answer does. The page shows them with the time left, and asks `wait`
   every two seconds while it is in view.
2. **A device that opens her** finds the request in `status` (`keys.asking`: what the device calls itself, since when, until when) and
   shows a card above the talk: which key he is adding, only with that device in his hand, and that unlocking her never asks for a
   number, so whoever only wants to unlock presses "No, that isn't me". He types the number; the page never has it, so nothing can fill it in. `begin` with the number gives
   the challenge for one touch with a label of its own (`noevia/agents-door/add-key/v1`), `answer` brings the touch. Her door binds
   it to this one request and its key, counts wrong numbers (`wrong_number` with `left`) and locks adding after three (`too_many`
   with `retry_after`). "No, that isn't me" is one press.
3. The new device hears `added` and unlocks with its own passkey.

The new passkey gets a random `user.id` each time, because an authenticator replaces the one it has for the same `user.id`: his
sign-in passkey stays. It is not stored here and signs nobody in to Noevia. A passkey made for a request that then came to nothing
stays in that device's passkey list and opens nothing.

`keys.list` in `status` names everything that opens her: what the device called itself and the day, or neither for a key set by hand
on her machine. While one isn't `noted`, every device that is unlocked says "A new key was added to her door". The whole list is
behind "What opens her" in her menu. Keys are removed on her machine, never from here.

An older door has no `keys`, and answers `can` with no: then none of this is offered. The names come from a device that wasn't let in
yet, so they are one plain line of at most 40 characters, with hidden signs taken out or shown. The log has `key`, one word and the
milliseconds, and nothing for a `wait` that still waits.

## A password for her page

For a browser without passkeys, or a device whose passkey window comes to nothing. It is one more way to use what a passkey has
opened: only a page that a passkey has opened can set, change or remove it, and what the password opens lasts 4 hours and may do less.
Her door keeps it, counts the tries, sets the pauses and decides what a session may do. This app adds no second count.

**On its way.** The password goes from the body of one request (4 KB at most) into one line to her door. On the server it is in no log,
error, header, address or file; the body, the text and the line that held it are wiped after use. What the network library, `ssh` and the
browser keep for a moment is out of the app's hands. On the page it is in the box and in one object, in no attribute, storage or address.
It outlives the turning of a phone and goes when it was used, when he leaves the page, when she locks and at a sign-out. The browser's
password manager gets a user name of its own, `Novie`, and so is asked to keep an entry beside the one for Noevia. A phone may still offer the
Noevia one, because the address is the same. Taken, it goes to her door as a wrong try and opens nothing.

**Locked.** The passkey stands first and "Use a password" below it. In a browser that knows no passkeys the password stands first. The
page can't know whether one is set, because her door tells nobody who isn't in: a wrong password and none at all are the same answer, and
where to set one is always said. `can` asks only whether her door knows passwords: a list of sessions with an unlock no door gives out is
`locked` there and `bad_request` with an older one. Then none of this is offered. A pause is counted down from `retry_after`, never
shorter. Without a time (`too_many` alone) the page says that a passkey opens the way again.

**Setting it.** Twice the same, at least 12 characters, with hints while he types; whether it is good enough, her door says (`weak` with
`why`). His Noevia password is the one thing her door can't know, so this server compares it (`why` is `noevia` then): only after the door
has said that the unlock is good and a passkey's, and as often as a sign-in may be tried, five in a quarter of an hour, counted for the
account. If it can't be compared, nothing is set. Setting and removing close everything the password had opened.

**What is open** stands in "What opens Novie": what opened it, since when, last used when, what the device calls itself and roughly from
where. The server fills in the place, and only from the marks of the tunnel: over the internet, and the country it names. Without them the page says
that nobody knows. It never says that somebody is at home, because an address in the home network proves nothing behind a tunnel. Every
step answers with her door's own list, and the page shows nothing else: a session is closed when that list no longer has it. When no answer
comes, the list is fetched; when that doesn't come either, the notice and the page say that it didn't get through, and the next look at her asks
again. "That wasn't me" looks done only when `status` has said that the password is gone. A page opened
with the password closes only what the password has opened.

**A new device.** `signins` in `status` rises when a device her door doesn't know opens her with the password. Every other open page then
says so, until he has said "That was me". Her door takes that for every new device there is. So with several there is one answer for all, and the
list is fetched once more right before it: when somebody stands in it who wasn't shown, the page shows them and says nothing for him. A door whose
`password` in `status` has `"seen_names": true` is told which ones he means (`sessions`), and each has its own answer. "That wasn't me" ends that session, removes the password and leads to setting a new one. The
browser's id for this is random, kept in `noevia.v2.novieTab.device`, and opens nothing. It stays there after a sign-out: the next one who opens her
with the password in that browser is no new device.

One that came and closed again at once doesn't stand in any list, but her door's count has risen and stays. So each browser keeps for how many
new devices he has answered in it (`noevia.v2.novieTab.signins.`), and what the count says beyond that and beyond the new ones in the list is a
notice of its own: how many there were, with the way to the list and to removing the password. It never goes by itself, only when he says that
he has read it, in each of his browsers. The count tells neither when it was nor whether they are open now: a device is new only the first time, so
one that came back stands in the list like any other. The notice says that it may be closed or open, and no more. A device he closed with
"That wasn't me" is counted as answered only when `status` has said that the password is gone; after a reload before that it is told again.

**Every opening.** A door whose `password` in `status` has `"seen_names": true` keeps each opening with the password past its end, up to 100, with
his answer (`openings`). Then the page tells of every one that nobody has answered for, open or over: from what, when, from where and how it ended;
three at first, all of them at a press. An answer goes by name, 50 at a time, and only for what stands there; the door keeps it, so no other device
asks again. "That wasn't me" also counts for one that is over. The list is fetched when `opened` in `status` (every opening there ever was)
is another number than before, higher or lower. Where the number is missing (a door that doesn't count them, or can't read its file), that never
means "nobody was here": then the list is fetched once a minute. A page the password has opened can't answer; there "OK, I know" only ends the
telling in that browser. Its own openings are no news in a browser (`noevia.v2.novieTab.openings.`: their ids, those he has read there, and how
many had to go). When older ones weren't kept (`openings_dropped`), the notice says how many until he has read it, also when there is no opening to show, and "What opens Novie" says
it always. The count above is then left with what was there before the door kept any of this.

Such a door also lets a page that the password has opened remove it, never set it. That closes everything the password had opened, this page too,
and the lock screen says so.

When another tab of the same browser has answered or counted, the others fetch the list again.

**What needs a passkey.** Her door answers `need_passkey` for the Diary, for new keys and for setting the password. The page
doesn't offer them then, and says why, with the button for the passkey. Her live log is none of them: a password gets all of it, as a passkey does, so the page says nothing about it. "Allow once" is one of them too, except while `status` says
`"once_touch": false`: then a page opened with the password allows as any other does. Whoever adds the Diary to her page asks `password.mayDiary()` and
shows `NeedsPasskey` with `diary`. When he changes over on the same page, the session before that is closed. His talks (a new one, an older one) and how much she thinks
need no passkey: her door does them for either.

A second step (a code from an app, or a number shown on an open device) is not in the format yet. When a door asks for one (`code_needed`),
the page says that this version doesn't know it. Its place is the form in `UsePassword`. A notice on his phone isn't there yet either.

## What she is doing elsewhere

`doing` is asked for every few seconds while her page is in view. `words` are her own, `step` comes from a closed list without
her Diary, `thread` is the name of his chat with her. The app passes on only what belongs to the kind, whatever the door says:
place and thread only for `elsewhere`, for `own` nothing but her words, the time and a step she allows, for `here` the time and
the step, for `night` nothing. The time for `here` is her first sign in this answer, anew after her sleep, and
nothing while she hasn't begun. An older door leaves fields out; then the page says less. It draws all of it as plain text.

## She writes first

She can put a message into the open chat that answers nothing he wrote. In the history it is an ordinary message with `"began":true`.
`status` names the newest one in `began`: its id, its time, a `mark` that says which is newer, and whether he has seen it. Never its
words. `null` means that there is none; a door that is older, or can't say just now, leaves the field out, and the page keeps what it knew.

The page fetches it with the next look at her (on her own page within seconds; on another page of the app every 20 seconds while it is in view, and
at once when he comes back to it) and shows a dot beside it and on her sign in the menus. The dot goes when the message was
really in view, from its beginning to its end, by the rule of every question (`web/src/v2/components/use-seen.ts`): never on a hidden page,
never while it is locked, never under a box or a menu. Then `POST /seen` tells her door, which keeps it for all his devices. With several,
it goes up to the last one before the first that he hasn't seen. What doesn't arrive is told with the next look. Her door names only the
newest one, so when there are more the page asks how far he has seen, by telling the very first moment (`0000000000001`), which changes nothing. A message of his counts as
well. Nothing of it is stored in the browser.

## When the browser leaves

The answer is read to its end by a task of its own, whether or not a page still listens. A page that
comes back asks `status`, shows a waiting question again, and fetches `history` once nothing runs any
more. The app keeps no copy of an answer to hand out. If the app itself restarts, she goes on too; the
door reads her answer to the end.

A message whose fate is unknown goes back into the box under the same `message_id`, so sending it
again can never say it twice.

## Writing while she answers

He can go on writing; what he sends leaves at once. Her service takes the messages of this chat one after the
other and never two together. Her door takes five at once: the one she is at and four that wait.

- The messages leave the page one by one, each after the one before has arrived, so they can't change places.
  When one is refused, its words and those that would have followed are back in the box.
- While she is at something, the button says "Send when Novie is done". What waits stands above the box in its order,
  with a line that says what Stop does: it ends only her answer, then she reads the next one. "Change" and "Take back"
  both stop the run of a message that waits, so she never reads it. "Change" puts the words into the box; after
  "Take back" one press still does. Sent again they are a new message, because the door remembers the number of the
  old one. If she had begun on it in that very moment, the message stays.
- A message that may not have arrived when the network went is sent once more under the same number. The door
  says a number twice only as "already sent", with its run.
- A page that is opened later, or on another device, gets what waits from `status`: `waiting` with the run, the
  number, his own words and why (`behind`, `asleep`, `kept`). What she keeps over a restart can't be taken back. Of a
  very long message the door gives only the beginning; the page says so and doesn't offer to take it back. An older
  door has no such list; then the page says how many wait.

## Earlier messages, and his place

"Show earlier messages" puts them above; what he reads stays exactly where it is, also when a picture or a long text above it
is ready late (`lib/held-place.ts`, the same in every browser). Coming back to the app joins the newest page of the history to
what is there: what he has loaded stays. If more has been said than one page holds, up to four pages between are fetched; if
that doesn't reach, only the newest messages are shown, with the way to earlier ones, never a hole that looks like none. Her door forgets the way to
earlier messages when it starts again; the page then looks for it from the newest one, and the button stays.

## Telling her something in the middle of an answer

`POST /send` with `"while":"steer"` and the `run` of the answer she is giving is a hint for that answer, not a message of
its own. She reads it after the step she is at; nothing is broken off. Its line says what became of it:

| Event | The page |
|---|---|
| `added`, `at` `step` or `thought` | It stands in the talk: she reads it at the next step, or she is in one long thought and it waits for the next step or the end |
| `read` | She has read it. It stands before the answer it went into. Stopped in the middle of a step, she has it but hasn't gone on: it stands behind the stopped answer, and the page says that she has it for his next message |
| `queued` | That answer was over before she read it. Her door has sent it as the next message, once; the line goes on with its answer |
| `error` `not_read` | She was stopped before she read it. The words are back in the box |

Any other refusal puts the words back into the box too. When the line breaks, the page looks into `added`, `waiting` and the
history; until then the words stay in sight. A hint can't be taken back by itself, because it belongs to her whole answer.
A hint has at most 4 KB, because `added` tells other devices no more than that: over it there is no "Tell Novie now", the page
says so while he writes, and it can wait as a message. One that something else has sent and that is known only in part says so.
`steer` in `status` says whether her door can do this. Without it there is no "Tell Novie now"; what he sends waits.

## How much she thinks

A small word at the message box says which level is set. It opens the thinking slider of the model menu, with one dot for each level her door names (`web/src/v2/data/novie-level.ts`,
`surfaces/NovieLevel.tsx`). Which level is set is what her door answered last, never what was pressed: while a choice is on its way the page says so, and when the door sets another level or refuses, that
is shown and said. When no answer comes, the page asks what is set. A level without a word in this version keeps the name the door gave it.

- It counts from his next message, for this talk (`holds` `talk`) or for her everywhere. An answer she is giving keeps its level. Where she then reads the whole talk again (`rereads`), the page says it before he
  chooses. A message he sends right after a choice waits until that has arrived, five seconds at most.
- `choice` in `status` counts his choices, on whichever page. When it changes, or another talk is open, the page asks `choices` again; also when the menu opens, because another model has other levels.
- An older door has no `choice`: then nothing of this is shown, and it isn't asked. With fewer than two levels there is the word without a button.
- On a narrow page the level has a row with the buttons. While the view is low (a phone's keyboard, a small phone on its side) or a new device asks, that row is needed and the level isn't there.
- Which model she runs on is in the door's answer too. The app passes it on to no page.

## Several talks

He can begin a new talk and go back to an older one: on a phone behind one button in the head of her page, on a computer in the side list under "Our talk" (`web/src/v2/data/novie-talks.ts`,
`surfaces/NovieTalks.tsx`; what belongs to a talk is in `novie-tab.ts`, "His talks"). A new one starts fresh, she keeps her memory, and nothing is deleted; the page says so before and after the press. One talk is
open, on every page of his. `chat` in `status` names it, and the page goes by that, never by the press.

- **Nothing is broken off for another talk.** While she answers, while a message of his waits, while she asks something, and while he is speaking into the box, the talk stays, and the page says why. Her door says the
  same (`busy`) when she is at something this page doesn't know of.
- **His words and his choices go into the talk he saw when he pressed, or nowhere.** The page names it (`chat` in `POST /send`, also for a hint, and in `POST /choose`). A door with `chat_check` in `status` looks itself which
  one is open; for an older one the server asks `status` right before, which leaves a small gap: a talk that another device opens in that very moment gets his message. The page says so when that talk's history proves it (his words, from the time they were under way, with the answer
  this page has read), and never as a guess. Is it another one, the answer is `other_chat` and nothing was sent: his words stay with the talk he wrote them in, the page goes
  along, says which talk is open now and where his words are, and one press leads back. A send that waits (for a level on its way, for what became of a broken answer) takes the words of the press and nothing else, and a second press meanwhile is the same message.
  It waits five seconds at most; then Send is his again and his words are in the box. No request of the page waits for ever: a short one ends as a broken line does when no answer has begun after 45 seconds, a message when its line says nothing for 60. Her door says every 15 seconds that it is there, however long she thinks; and what
  has begun to come may take five minutes. An upload has no such limit.
- **While another talk is on its way** nothing can be typed, sent or said, and the page says so.
- **What isn't sent belongs to its talk:** the words in the box with their number, files, and what he took back. It is there again when he is back, also after a reload, and the list says where something stands.
  A file still on its way stops and goes on when he is back.
- **He comes back to the line where he was,** and what he had loaded is still there, as long as the page is.
- **Something new in another talk** (an answer she had kept over a restart, for example) is shown as new there, with a dot on the button. For that the browser writes down how far he has seen each talk, by id and time. In a
  talk this browser has never had open, nobody here knows, and nothing is claimed. The list is asked for once a minute while the page is in view.
- **When another device opens another talk,** the page goes along with its next look at her and says so.
- **Names.** Her door has none. A talk is called by his first words there, asked for one at a time and only for the rows he sees; the server looks three pages of 100 back at most, and beyond that the talk has its day. The names
  live in the page's memory, go with the lock, and are in no log.
- **His Diary's talks are never in this list.** Her door leaves them out, and the server drops any that says it is one.
- An open list of hers beside the talk stays open: it belongs to no talk. The thinking level belongs to one, so the page asks for it again.
- An older door has no `chats`: then none of this is shown.

## When an answer fails, and what she is doing

`reply` with `result` `failed` carries a `code`:

| `code` | The page |
|---|---|
| `kept` | She has the message and answers later. The page never offers to send it again, keeps it in its place and looks every 30 seconds, for an hour, until her answer is in the history |
| `away` | The line to her broke; she may have it. The page looks into the history first, then for about four minutes. Only after that it says that he can ask again |
| `limit` | She stopped at her step limit and `text` is her own summary. Shown as her answer; no offer to send again |
| `model`, `too_long`, `door`, `failed` | Says what happened, and that he can ask again |

A code this version doesn't know, or none (an older door), counts as `failed`. `asleep` in the middle of an
answer says that she goes on when she wakes.

`step` events say what she is doing. The server passes on `step`, `kind`, `title`, `detail`, `since` and
`state` and nothing else: `kind` from a closed list (an unknown one becomes `tool`), `title` and `detail` as
one plain line of at most 40 and 60 characters without invisible signs. A step that can't be read is left out
and the answer goes on. `status` and `history` have no steps, and the log has none. The page does not show
them yet.

## Files she made

She can give him files with an answer. `reply` and `message` then carry `made`: an id, a name, a type and a size for each, at most ten.
Under her message stands a card for each one. Nothing is fetched before he presses it, or its Save.

`GET /made?made=<id>` asks her door for one by its id, never by a path. The bytes are counted as they come, and over 5 MB the line is hung up. Nothing of
a file is written to a disk here, and the log has `made`, one word and the milliseconds. The answer is always something to save: `attachment`,
`nosniff`, `no-store`, a policy that lets nothing run or load, and a type from a list of our own, told by the bytes themselves: the four kinds of picture,
PDF, plain text, or just bytes. **A web page or a drawing of hers is plain text there, never `text/html` or `image/svg+xml`.** The name for saving
comes from the page in a header, because her door gives only the bytes here and an address can end up in a log; folders, line breaks and hidden signs are taken out of it.

| Her door says | The page |
|---|---|
| Markdown, text (code too) | The words as they are, with Copy. Of more than 512 KB only the beginning, and it says so |
| PNG, JPEG, WebP, GIF | Large |
| Web page | Behind the wall of the previews (`web/src/v2/lib/wall.ts`): no scripts, nothing loaded or sent. Not over 512 KB |
| SVG | A photograph of it: drawn once onto a canvas by the same file, and shown as a PNG. One that moves stands still. When it can't be drawn it can only be saved. Not over 512 KB |
| PDF | Save only, and it says so |
| Anything else | Save only |

The name decides nothing. When her door's word and what the server found in the bytes don't agree, the file can only be saved. `not_found` means that the
file is gone: her door keeps the newest ones, and an older message goes on naming those it no longer has. An older door has no `made`, and then there are no cards.

## Her tasks

Off by default, and with two switches. `NOEVIA_NOVIE_TASKS=1` lets the server keep them; `NOEVIA_TRY_NEW_ACCOUNTS` names who may see them, and each of
those switches them on for a device in Settings. Without both the routes answer 404 and nothing is saved. Then "Our tasks" in her menu opens
`#/agents/our-tasks`: one box, and what became of each. Only that box makes a task. An ordinary message is never looked at for it.

| Route under `/api/novie-tab` | Does |
|---|---|
| `GET /tasks` | All open tasks, the last fifty that are done, how many wait for his answer (`needs_you`), and `number`, which `status` says too (`tasks`): the page asks again when it changes |
| `GET /task?task=` | One, with its whole talk, read from her door each time. `before` for earlier messages |
| `POST /task` | `act`: `add`, `reply`, `answer`, `retry`, `done`, `stop`; `write` is a number of the page's for this one press |
| `GET /task-write?write=` | Whether that press has arrived |

- **A talk of its own.** Each task has one at her door, under a random key (`own`) that the server makes and no page gets. A door that doesn't say `own` in
  `status` has no such talks: then there are no tasks, nothing is sent, and nothing goes into Our talk instead.
- **Saved, then sent.** The task and the number of its message are written down first. If that fails, nothing is sent (`not_kept`). The same `write` twice is
  the same press, and her door takes a number once.
- **It goes on without the page.** From its first byte such a request is carried out by itself (`on_its_own`): his app may be shut at any moment. It is read
  only when it is his, must arrive within 10 seconds, takes one of 16 places, 64 KB and 50 seconds at most.
- **Her question.** She gets his words with the task's number and one note (`framed` in `novie_tab/tasks.rs`; he can open it on the page of the task, letter for
  letter). An answer that ends with exactly this block is a question, anything else is her answer (`read`): a line `TASK-QUESTION: <question>`, then up to
  eight lines that begin with `- `. Up to three are buttons. With more none is, and her words stand on the page as she wrote them. Not in a quote or in code, and not when that line stands in his own words.
  **A limit:** what she copies from a page or a file she has opened herself can't be told apart. Then a wrong question stands there, and its buttons can only answer.
- **An answer is never an "Allow".** A press sends the place of a choice for that one round. A command she wants to run in a task is asked with the card of Our talk
  (`ApprovalCard`), on the page of that task. `POST /approval` then names the `task`; the server and her door both check that the run is one of that talk.
- **The state is the server's.** `waiting` (she has it and hasn't begun, with why where her door says it), `working` (from her first sign on), `needs_you` (`question` or `approval`), `ready`, `put_off` (she ended with exactly one final line `TASK-NOT-NOW: <her words>`: no light, not counted in `needs_you`, doesn't block other tasks, words kept in memory only; both a question and `TASK-NOT-NOW:` in one answer is a plain answer), `checking`, `unclear`, `failed`, `stopped`, `done`. Only he makes it
  `done`. One task is with her at a time; a second is refused (`one_at_a_time`) and stays in the box.
- **In the file** "put off" is an answer of hers (`ready`) with `put_off` as its reason. No table was changed for it: an older app opens the file as ever and shows such a task as answered, with all its buttons.
- **When nobody read along.** After a broken line or a restart of the app a task is `checking` until her door has said what became of that message (`answer`).
  That takes his unlock, which is stored nowhere, so it waits until he opens her page. What her door can't say either is `unclear`, never `ready`, and it is
  asked again now and then. Nothing is sent to find out.
- **Stop** needs no unlock; the page then hears only `stopping`. It counts when her door has said so, and with that first word the route has answered, in a task and in the talk; what the door says after it is not waited for. A door whose `own_has` names `stop_helpers` is asked with a Stop of a task (`"helpers": true`, with his unlock) what became of her helpers, and the task has it in `helpers` once it is said: `ended`, and `left`, where only 0 says that no helper works any more and null that nobody can say. A command she started is not counted there, and the page says nothing of one. It is kept in memory alone. One that doesn't name it is never asked: it would refuse the Stop. It wins against an answer of his in the same moment. When he had allowed a command in that
  run, the time of it is kept (`allowed`), and the page says that it may already have run. It ends her turn and no helper she has sent out: while her door says that one is still at it, so does
  the page (`stopped`, `helpers`); when nobody can say for 30 seconds, nothing is said, and Done takes it away. Whether she has a helper after a Stop
  of her question is asked only by the app that heard the Stop: after a restart in between nothing is said of it.
- **`step`** is the kind of the step she is at right now, from the door's fixed list (`searching`, `writing`, …), for a picture. Null when nobody reads along, when she is at none, and for the Diary and a kind without a name. Never a title or a word, and never on the disk.

## What is kept

Of the talk, nothing. Of a task that he adds: his first words, the state, the runs and the times, in `novie-tasks.db` in the data folder (`0600`, in its backups,
deleted with the account). Her question with its choices, his later answers and what she said are never in it, whatever her door says of the Diary: it knows what was opened in that talk,
and not what her own memory brings into it (`VOUCHED`). Her question and her answer are in this process's memory; after a restart they are read from the task's talk at her door with the first look at her. His later answers aren't: then "Try again" is there for the first message of a task only.
Deleting the account deletes the keys, too; the talks at her door stay with her.
No unlock, and no word of a task in a log or in the browser's storage. The browser keeps the random number, the kind and the time of a write under way
(`noevia.v2.novieTasks.`), five for each tab at most and for a day at most, until he has heard what became of it.

Of everything else that is said: no database, chat list, title, search index, notification or export. Every
answer is `no-store`. A log line is `[novie-tab]`, the kind of request, one word for how it went, and
milliseconds. In the browser the chat lives in the page's memory; what is stored is that the note about
the passkey was read, when unlocking last came to nothing, a random id for this browser and until when the password had opened her (above),
and his own words that she doesn't have, for this account alone:

- a hint in the middle of an answer (`noevia.v2.novieTab.hints`), because her door holds that in its memory only. It goes as
  soon as she has read it, it has become a message of its own, or it is back in the box;
- how far he has seen each of his talks (`noevia.v2.novieTab.seen`): ids and times, no words;
- his draft (`noevia.v2.novieTab.draft:` and the tab's name): what stands in her box, in each of his talks, and a message that may not have arrived
  yet, with its number, so that it can't be said twice. A message that came back keeps its number for as long as it stands in the
  box. The draft goes as soon as she has it and a day after he last wrote. A locked page says nothing about it. When the browser
  has no room, or the draft is longer than 400,000 letters, nothing is written down, and no older draft stays in its place.
  Each of his tabs has a draft of its own and never touches another's. When a tab is gone, the next new one takes over what it
  left, into an empty box only; which tabs are still there, the browser's locks say. Without them, one tab is assumed.

All go with a sign-out. A sign-out, a session that is gone or another account in the browser
empties it, and an answer that still runs is no longer read by that page.

The text travels to the browser the same way as the rest of the app, so through your proxy or tunnel
if you use one.

## Turning it on

| Setting of `web` | Value |
|---|---|
| `NOEVIA_NOVIE_TAB` | `1`. Unset, empty or `0` is off |
| `NOEVIA_NOVIE_TAB_ACCOUNT` | The account's id |
| `NOEVIA_NOVIE_TAB_DOOR` | `<user>@<private address>:<port>`; a name or a public address is refused |
| `NOEVIA_NOVIE_TAB_KEY_FILE` | The private key in the container, for example `/run/novie-door/key` |
| `NOEVIA_NOVIE_TAB_HOST_KEY_FILE` | A file with one line: `novie-door ssh-ed25519 <host key>` |
| `NOEVIA_NOVIE_TASKS` | `1` keeps the tasks he gives her. Unset, empty or `0` is off. Needs `UI_DATA_DIR`. Seen only by accounts in `NOEVIA_TRY_NEW_ACCOUNTS` |

The key belongs to the app's user (`10001`) with mode `0400`; the host key file must not be writable
by others. Mount both read-only:

```yaml
    volumes:
      - <folder on the server>:/run/novie-door:ro
```

On her side the key's line in `authorized_keys` starts with `restrict,command="<the door>"` and
`from="<the server>"`. With the switch on and a setting missing or malformed, the web server doesn't
start and names the setting. To turn it off, set `NOEVIA_NOVIE_TAB=0` and recreate `web`; removing the
line in `authorized_keys` cuts it at once.

## Speaking

Off by default, and only for the same account in its open chat. A microphone stands in the box while the box is empty. One press listens, the next one stops; what
was said comes back as text **in the box**, where it can be changed. Nothing is sent by itself.

- **Sound.** The page makes plain samples itself (16 kHz, one channel, 16 bit, no header; `web/src/v2/lib/plain-sound.ts`), two minutes at most, so no program on
  a server ever has to decode a sound format that came from a browser. The browser's own speech recognition is never used: it can send the sound to its maker.
- **The way.** `POST /api/novie-tab/hear` with the samples as the body. The server asks her door whether the chat is still open, then starts one `ssh` with the same
  fixed arguments as for her door, but with **a key, a user and a pinned host key of its own**: one JSON line, the sound, one JSON line back. The format is that of the
  listening service (`integrations/dictation/README.md` in the novie repository).
- **The microphone** opens with a press only. It is let go with the second press, after two minutes, when the page is hidden, with Cancel, at a lock, a sign-out, or
  when the page is left. The last four throw away what was heard. All of them work from the first moment, also while the browser still asks or the sound file loads:
  whatever is open by then is shut before the page says "off", and a "yes" that comes too late shuts it again at once. Words that come after a sign-out are dropped by the server and by the page.
- **The header.** Every answer of the app carries `Permissions-Policy: microphone=()`. Only the app's own page, for that one account and with this switch on, gets
  `microphone=(self)`. After signing in on a page that was loaded before, it takes one reload; the page says so.
- **What is kept.** Nothing: no sound, no text, no length of a text, in no file, storage or log. A log line is `[novie-tab] hear`, one word for how it went, and
  milliseconds.

| Setting of `web` | Value |
|---|---|
| `NOEVIA_NOVIE_HEAR` | `1`. Unset, empty or `0` is off. Needs `NOEVIA_NOVIE_TAB=1` |
| `NOEVIA_NOVIE_HEAR_AT` | `<user>@<private address>:<port>` of the listening service; not the user of her door |
| `NOEVIA_NOVIE_HEAR_KEY_FILE` | Its private key, for example `/run/novie-hear/key`; not the key of her door |
| `NOEVIA_NOVIE_HEAR_HOST_KEY_FILE` | A file with one line: `novie-hear ssh-ed25519 <host key>` |

Codes when there is no text: `too_long`, `bad_request`, `busy`, `no_room`, `broken`, and `lost` when the service isn't there, breaks off, doesn't answer in time (20
seconds after nine quiet minutes, otherwise 10) or says something this version doesn't know.

His sound has 130 seconds to arrive. After that it is dropped, so a phone that lost its network doesn't keep the one place.

Under the account's Diary lock he can still speak: like her door, the listening service is one private address with a pinned host key.

## Tests

`rs/contracts/novie-door/made-up-door.cjs` is a made-up door with a made-up Novie behind it. The Rust
tests (`tests/suite_2/novie_tab.rs`) find it in place of `ssh`, and the stub server uses it for the
browser checks (`web/qa/v2-novie-tab.cjs`; `v2-novie-level.cjs` for how much she thinks; `v2-novie-talks.cjs` for several talks; `v2-novie-add-device.cjs` with two browsers; `v2-novie-password.cjs` with one that knows no passkeys). It connects to nothing. `rs/contracts/novie-hear/made-up-ear.cjs` is the same for the listening service.

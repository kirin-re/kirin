# Writing for Kirin

Everything Kirin says is written by someone: a button label, a toast, a
doc comment, a line in AGENTS.md, a commit message, a report at the end of
a session. People read Kirin's text while they are trying to understand a
program that someone else wrote and nobody documented. They have no
patience left for ours. Write so it costs them nothing.

These are opinions, held firmly. When one of them makes a sentence worse,
the sentence wins.

## Say the thing

Lead with the fact, the decision or the failure. A reader who stops after
the first sentence should still know what happened.

Bad: "There was an issue while attempting to load the selected file."
Good: "Could not open dockerd: the engine ran out of memory (limit 4 GiB)."

Skip the run-up. Phrases like "It is worth noting", "Basically",
"In order to" and "This section describes" carry nothing; delete them and
reread. A paragraph that restates its own first sentence at the end can
lose the last sentence.

## Name the actor

Write who does what. Kirin, the engine, the user, background decoding: one
of them did it, so say which.

Bad: "The cache is invalidated when types are edited."
Good: "Editing a type loads a new decompile server; the old one stops
after ten idle minutes."

Passive voice is fine when nobody cares who acted ("Strings are listed in
a window per view"). It is not fine when it hides who is responsible,
especially in errors. If Kirin failed, Kirin says so. If the file is
wrong, the message says what is wrong with it.

## Be exact, and show the number

Kirin is a tool for exact people. Use the real noun: *function start*, not
*entry point thing*; *working copy*, not *temp file*; *Kuna*, not *the
backend*. Domain terms (relocation, build ID, thunk, p-code) are not
jargon here. Business words are: leverage, robust, seamless, ecosystem,
landscape, streamline. So is the vocabulary that marks generated text:
delve, crucial, comprehensive, nuanced, showcase.

When a number exists, give it, with its unit and its source. "Fast"
means nothing; "3.8 s instead of 9.4 s on typst (30 MB, warm cache)" can
be checked and repeated. The benchmarks in AGENTS.md say what binary,
which version and what the timing includes. Keep doing that.

Avoid *always*, *never* and *every* unless you checked. If you did check,
say what you checked.

## Interface text

Labels are sentence case and short: "Import binary", "Show logs",
"Copy report". A command that opens a dialog before acting ends in an
ellipsis character: "Open project…". Buttons are verbs that name the
result ("Recover", "Discard changes"), not "OK" or "Yes".

A message tells the reader what happened and what they can do next, in
that order, in plain sentences:

- "No named functions to export: name some first."
- "The project is busy. Import the file again in a moment."

Do not apologize, do not exclaim, and do not blame the user. Do not
expose internals unless the reader needs them to act: an error code
belongs in the log, a missing file's name belongs in the message.

An empty state says what would appear and how to get it: "Projects you
save or open appear here." A notice that a limit applies names the limit.
Kirin does not hide what it cannot do (see the remapping and decompiler
limits in AGENTS.md); it says so once, calmly, where the limit bites.

Keep one vocabulary. If the Inventory calls them *regions*, the menu, the
dialog and the docs do too. Commands come from one table, so their names
and keys appear in one form everywhere; never write a shortcut into prose
by hand where it could drift from `keybindings::DEFAULTS`.

## Comments and doc comments

A comment says why, or what the code cannot say for itself: the
constraint, the measurement that justified it, the bug it prevents.

Good: "Freeing a large program on the GUI thread stalled it for up to a
second, so retired snapshots are freed on a background thread."

Do not narrate the code ("loop over the functions") or its history ("now
uses X instead of Y"). History goes in the commit message. A doc comment
starts with what the item is or does, in the present tense, and states
the cases a caller will get wrong: units, half-open ranges, what `None`
means, which thread.

## Project documents

AGENTS.md and the files in `agents/docs/` are working references, not essays.
Write them so an agent or a new contributor can act on a paragraph alone:

- State the current behaviour, then the reason, then the evidence.
- Name files, functions and types in backticks so they can be found.
- When something is not done, say "Not yet:" and what is missing.
- Update the document in the same change as the code. A doc that
  describes last month's code is worse than no doc.
- Date entries that record a decision or a measurement.

Remove what has become false rather than adding a correction below it.

## Reports and commit messages

At the end of a piece of work, report what changed, how it was checked,
and what is still wrong, in that order. Say which executable a screenshot
came from and which test suites ran. If a test failed or a step was
skipped, say so plainly. Do not call something verified that was only
compiled.

Commit messages are lower case and short in the subject, like the
existing history ("compressed debug sections, support for external
debuginfo"), with detail in the body when the why is not obvious.

## Rhythm and form

Vary sentence length. Three short sentences in a row read like a
telegram; three long ones read like a contract. Prefer two examples to
three: a list of three is often two items and a filler.

Leave formatting to structure, not emphasis. Use lists for things a
reader will scan or follow in order, and prose for reasoning. Do not
start every bullet with a bold word. Do not use em dashes; a comma,
colon, semicolon or parentheses does the job, and the existing docs have
none. Use real arrows only in menu paths ("Help → Show logs"), where they
mean something.

Avoid the patterns that make text sound generated:

- "Not X, but Y" when only Y matters. State Y.
- A question you answer in the next sentence. Make it a statement.
- A one-line paragraph for drama.
- Words that perform importance: *crucially*, *simply*, *seamlessly*,
  *powerful*, *key*.
- A closing summary of what was just said.

## Before you finish

Read the text once as someone who has never seen the code. Then check:

- Does the first sentence carry the point?
- Is every vague word replaced by the specific one, every "fast" by a
  number?
- Does every error say what failed and what to do?
- Did the same thing get the same name everywhere?
- Is there a sentence that could go without anyone missing it? Cut it.

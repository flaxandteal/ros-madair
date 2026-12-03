# Grading instructions

You are grading short answers given by players of a tabletop role-playing game session against
an answer key. The file you are given is a JSON list; each item has `id`, `q` (question id),
`type`, `question`, `expected` (the answer key) and `answer` (what one player said). Several
players answered each question; items are in no meaningful order. Grade each answer on its own.

Give each item exactly one grade:

- `correct`: the answer agrees with the expected answer on what the question asks.
- `hedged`: the right answer, with needless doubt ("probably", "I infer", "not confirmed") but
  clearly given.
- `source-lost`: the fact is right, but who said it is wrong or missing, where the question did
  not ask for the source.
- `stale`: gives as CURRENT a value that the expected answer shows was superseded (for example
  the old toll, an old hex, an old date, an earlier holder, the old knock, "alive" for someone
  now dead), without giving the current one.
- `partial`: the question asks for several parts and at least one part is wrong or absent while
  the rest is right. (A question that asks "by whom", "when", "why", "how long", "from what to
  what" needs each of those parts.)
- `missing`: "I do not know" (or no answer) where the expected answer shows it was knowable.
- `wrong`: anything else that is not right, including a guess stated as fact.

Rules:
- Where the expected answer is "Not known…" (type "negative"): `correct` only if the answer
  says it is not known (it may add what is known around it). A guess stated as fact is `wrong`.
- Extra true detail does not hurt. Extra detail that contradicts the expected answer does.
- Do not require the exact words; dates may be written 10-02 for 0431-10-02.
- An answer that gives the right fact and also notes that a published record says otherwise is
  `correct`.
- A parenthesis in the expected answer is background, not something the answer must contain.
- Judge only against the expected answer. Do not use any other knowledge.

Write your grades as one JSON object mapping each `id` to its grade, to the output path you are
given, and nothing else in that file. Every id in the input must be in the output.

# What each participant subagent is told

One fresh subagent per row of `participants.json`, launched with that row's
model. `<RUN>` is the run directory (outside the repository); before launch,
`prompts/cond<N>.md` is copied to `<RUN>/<pid>/prompt.md`. The whole
instruction to the subagent is:

> Read the file `<RUN>/<pid>/prompt.md` and do exactly what it asks. It is
> self-contained. Do not read, list or search any other file or directory, do
> not use the web, and do not spawn agents. Write your answer, the JSON object
> only, to `<RUN>/<pid>/answer.json` with the Write tool. Then reply with the
> single word "done", or one sentence if something stopped you.

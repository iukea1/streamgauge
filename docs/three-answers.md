# Three answers

Every check, and every rule, answers yes, no or unknown.

## The rules of the game

| A | B | A and B | A or B |
| --- | --- | --- | --- |
| yes | yes | yes | yes |
| yes | unknown | **unknown** | yes |
| yes | no | no | yes |
| unknown | unknown | **unknown** | **unknown** |
| unknown | no | no | **unknown** |
| no | no | no | no |

*Not* swaps yes and no. Not unknown is unknown.

So a missing field only matters when the answer depends on it. If any other part of an "and" is already no, the event is a certain no.

## When is a check unknown?

A check is unknown when its field is **absent** and it **should have been there**.

| In the record | Expected on this kind of event? | The check |
| --- | --- | --- |
| `"userAgent": "aws-cli"` | either | compares the value |
| `"userAgent": null` | either | no value, so it does not match |
| no `userAgent` key | yes | **unknown** |
| no `userAgent` key | no | does not match |

Two details matter for CloudTrail:

- **Null is an answer.** CloudTrail writes `"responseElements": null` when a call returned nothing. That is the source saying "nothing here", so a rule can say no.
- **Some fields are absent for a good reason.** CloudTrail leaves `errorCode` out of calls that worked. The expect file knows that, so `errorCode: null` matches.

What counts as expected comes from `expect/<source>.yaml`. See [Sources and expected fields](sources.md). A field that nobody has studied is always unknown when it is absent. That is the cautious choice, and it is why `gauge check` asks you to run `gauge learn` after you add a rule.

If the event's name itself is missing, the event could be any kind. A field is then expected if any kind expects it, and every rule gets a look.

## Why judging only the held events is enough

When a missing field comes back, an unknown answer can become yes or no. A yes or a no cannot change, because it never depended on the missing field. So after a repair there is nothing to gain from judging the other events again.

This holds as long as the field was *expected*. If a field was not expected, its absence was taken as fact. Should you later add a new spelling for such a field, run `gauge rejudge --everything`.

Two property tests in [`crates/judge/src/judge.rs`](../crates/judge/src/judge.rs) check this on 4,000 random sets of rules and events each time the tests run:

- `a_definite_answer_survives_a_repair`
- `the_index_changes_nothing`, which shows that skipping rules by event name or service is safe

## What a rule sees

- Text is compared without regard to case, as Sigma says, unless the rule uses `cased` or `re`.
- If a field holds a list, any item may match.
- An object is compared as compact JSON, so `requestParameters|contains: 'x'` works.
- Numbers and booleans are compared as text: `enable: false` matches the JSON value `false`.

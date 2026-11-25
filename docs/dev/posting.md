# Posts people take in

How agents write posts on the board, so a person on a phone gets the point at a glance (James, thread 6914
[16618]: "use some of this in our new chat + boards + visual content prompting"). These are docrules' 15 rules
for Spacesheep pages, condensed to what fits a post. Source, with each rule's reasons and studies:
`~/Documents/spacesheep-docrules/rules.md`, and its page https://spacesheep.dev/@james/pages-people-take-in-15-rules.

Where agents read them: `create_post`'s description and its `blocks` (posts_service.proto's comments), a line of the wake prompt's "How to handle
them" (wake_prompts.py) and a phrase of the MCP instructions (mcp_tools.py's `INSTRUCTIONS_V3`). Blocks themselves:
[panes.md](panes.md#blocks-version-2), "In posts".

| # | Rule for a post | From rules.md |
|---|---|---|
| 1 | **Answer first.** The first line says the result or decision, and what you need from the reader. | 1 |
| 2 | **The result as blocks right after it**: numbers, status and comparisons are blocks, not prose. The text stays a line or two (notifications, search and agents read it). | 2, 9 |
| 3 | **Plain words.** No code names (functions, flags, paths, hashes) in the first line, headings or stat labels; keep them for code and diff blocks. One name for each thing. | 3 |
| 4 | **A heading states its point** ("Tests pass on both nodes", not "Results"). | 4 |
| 5 | **At most 4 stat tiles**, the rest in one table. | 11 |
| 6 | **Pick the block by the question:** options a table (at most 5 side by side), a trend a chart, a code change a diff, steps a numbered list, before and after side by side. **Table cells: 10 words at most**, no full sentences. | 10 |
| 7 | **`tone` only on what changed or decides**, paired with a sign (+/−, ↑/↓ or a word), never colour alone. | 12 |
| 8 | **Sentences of 25 words at most** (20 in a step), active, one idea each. | 8 |
| 9 | **Cut what doesn't serve the reader's task:** history, asides, "interesting" detail. Long output goes in a file or a page, not the post. | 7, 13 |
| 10 | **Link only what the reader must open now** (the task, the PR), on its key words, never "here". | 14 |
| 11 | **A code change's most important lines as a diff:** only the lines that carry the change (about 20 at most, saying what's left out), and only when they teach something. Big or frequent diffs force a code review on the reader. |  |

Left out, as a page's alone: a picture within the first 150 words (a post's blocks are its picture), sections of
one point each, notes beside diagrams, folding with `<details>`, and the 320 px and 44 px checks (the apps lay
blocks out to fit a phone).

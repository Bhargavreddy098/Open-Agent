---
name: git-pr-automation
description: >
  Manage clean Git branches, atomic commits, diffs, rebase conflict resolution,
  and concise pull request descriptions with verification evidence.
license: MIT
metadata:
  category: git
  pack: openagent-core
---
# Git & PR Automation

1. Check `git status` and `git diff` before staging to avoid unrelated files or secrets.
2. Keep each commit focused on one verifiable change with a clear imperative subject.
3. Run the relevant test and lint checks before pushing or opening a PR.
4. Write PR descriptions covering: goal, key changes, verification evidence, and known risks or follow-ups.
5. Never force-push shared branches or rewrite published history without explicit approval.

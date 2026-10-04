"""Projects: the one syntax for initiatives, projects, epics, tasks, milestones and sprints.

Pure code with no database or routes: core's projects model and /v1 (server) call it, and so do
`mb projects` and the MCP tools. Spec: docs/dev/projects.md.
"""

from .diff import diff, from_api
from .evidence import Ref, find_refs, move_for, push_events
from .model import CATEGORIES, DEFAULT_KINDS, LEVELS, OUTCOMES
from .syntax import (Cadence, Problem, ProjectFile, ProjectFileError, parse_project, parse_workspace,
                     render_project, render_workspace)

__all__ = [
    "CATEGORIES", "DEFAULT_KINDS", "LEVELS", "OUTCOMES", "Cadence", "Problem", "ProjectFile", "from_api",
    "ProjectFileError", "Ref", "diff", "find_refs", "move_for", "push_events", "parse_project", "parse_workspace", "render_project", "render_workspace",
]

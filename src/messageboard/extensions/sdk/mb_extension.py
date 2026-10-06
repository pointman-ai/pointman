"""The old name of pointman_extension (James, thread 2255 [3561]: everything is pointman now). An
extension that still says `from mb_extension import Extension` keeps working for one release."""
from pointman_extension import *  # noqa: F401,F403
from pointman_extension import Cancelled, Extension, Job, Retry  # noqa: F401

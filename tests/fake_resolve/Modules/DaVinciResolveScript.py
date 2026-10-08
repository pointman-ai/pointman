"""A stand-in for Resolve's scripting module, enough for the Resolve extension's tests: one project
with two timelines, renders that take a few polls, stills and markers. With FAKE_RESOLVE_VIDEO set,
a render is a real second of video (ffmpeg's test pattern), for tests that publish it."""

import os
import subprocess
from pathlib import Path

PNG = (b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90wS\xde"
       b"\x00\x00\x00\x0cIDATx\x9cc\xf8\xff\xff?\x00\x05\xfe\x02\xfe\xa7\x9a\xa0\xa0\x00\x00\x00\x00IEND\xaeB`\x82")


class Item:
    def __init__(self, name, start, end):
        self._n, self._s, self._e = name, start, end

    def GetName(self): return self._n
    def GetStart(self): return self._s
    def GetEnd(self): return self._e


class Timeline:
    def __init__(self, name):
        self.name = name
        self.markers = {}

    def GetName(self): return self.name
    def GetSetting(self, key): return {"timelineFrameRate": "25", "timelineResolutionWidth": "3840",
                                       "timelineResolutionHeight": "2160"}.get(key, "")
    def GetStartFrame(self): return 86400
    def GetEndFrame(self): return 86400 + 250
    def GetCurrentTimecode(self): return "01:00:02:00"
    def GetStartTimecode(self): return "01:00:00:00"
    def GetTrackCount(self, kind): return 1
    def GetTrackName(self, kind, i): return f"{kind[0].upper()}{i}"
    def GetItemListInTrack(self, kind, i): return [Item("intro.mov", 86400, 86500), Item("talk.mov", 86500, 86650)]
    def GetMarkers(self): return dict(self.markers)

    def AddMarker(self, frame, color, name, note, duration, custom):
        if frame in self.markers:
            return False
        self.markers[frame] = {"color": color, "name": name, "note": note, "duration": duration, "customData": custom}
        return True

    def DeleteMarkerByCustomData(self, custom):
        for f in [f for f, m in self.markers.items() if m["customData"] == custom]:
            del self.markers[f]
        return True


class Project:
    def __init__(self):
        self.timelines = [Timeline("Edit v3"), Timeline("Shorts")]
        self.current = self.timelines[0]
        self.settings = {}
        self.polls = 0
        self.stopped = False

    def GetName(self): return "Loft Video"
    def GetTimelineCount(self): return len(self.timelines)
    def GetTimelineByIndex(self, i): return self.timelines[i - 1]
    def GetCurrentTimeline(self): return self.current
    def SetCurrentTimeline(self, tl): self.current = tl; return True
    def GetSetting(self, key): return "25" if key == "timelineFrameRate" else ""
    def IsRenderingInProgress(self):
        if self.polls > 0 and not self.stopped:
            self.polls -= 1
            return True
        return False
    def SaveAsNewRenderPreset(self, name): return True
    def LoadRenderPreset(self, name): return True
    def DeleteRenderPreset(self, name): return True
    def SetCurrentRenderMode(self, mode): return True
    def GetRenderCodecs(self, fmt): return {"H.265": "H265", "H.264": "H264"}
    def SetCurrentRenderFormatAndCodec(self, fmt, codec): return True
    def SetRenderSettings(self, s): self.settings = s; return True
    def AddRenderJob(self): return "job-1"
    def DeleteRenderJob(self, job): return True
    def StopRendering(self): self.stopped = True

    def StartRendering(self, job):
        self.polls = int(os.environ.get("FAKE_RESOLVE_RENDER_POLLS", "2"))
        self.stopped = False
        out = Path(self.settings["TargetDir"]) / f"{self.settings['CustomName']}.mp4"
        if os.environ.get("FAKE_RESOLVE_VIDEO"):
            subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=640x360:rate=25",
                            "-t", "1", "-pix_fmt", "yuv420p", str(out)], check=True, stdin=subprocess.DEVNULL,
                           capture_output=True)
        else:
            out.write_bytes(b"\x00\x00\x00\x18ftypmp42fake")
        return True

    def GetRenderJobStatus(self, job):
        if self.polls:
            return {"CompletionPercentage": 50, "JobStatus": "Rendering"}
        return {"CompletionPercentage": 100, "JobStatus": "Complete"}

    def ExportCurrentFrameAsStill(self, path):
        Path(path).write_bytes(PNG)
        return True


class ProjectManager:
    def __init__(self): self.project = Project()
    def GetCurrentProject(self): return self.project


class Resolve:
    def __init__(self):
        self.pm = ProjectManager()
        self.page = "edit"

    def GetProjectManager(self): return self.pm
    def GetVersionString(self): return "20.2.0 (fake)"
    def GetCurrentPage(self): return self.page
    def OpenPage(self, page): self.page = page; return True


_resolve = Resolve()


def scriptapp(name):
    return _resolve if name == "Resolve" else None

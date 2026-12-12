# Analysis that runs in the background, as shown in the status bar.

analysis-applying-changes = Applying analysis changes…

## Analysis slot of the status bar

status-analysis-stopped = Analysis stopped
status-analysis-complete = Analysis complete
status-analysis-idle =
    { $count ->
        [one] Analysis idle, { $count } function deferred
       *[other] Analysis idle, { $count } functions deferred
    }
status-analysis-memory-paused = Analysis paused at memory limit
status-analysis-preparing = Preparing analysis
# $done and $total count functions.
status-decoding-progress = Decoding { $done } / { $total }
status-paused-progress = Paused { $done } / { $total }
status-analysis-memory-paused-description = Analysis paused to keep memory free after { $done } of { $total } functions. Resume it, or change Analysis memory in Preferences → Analysis.
status-analysis-stopped-description = Analysis stopped. See analysis notes for details.
status-analysis-complete-description = Analysis of all found functions is complete
status-analysis-idle-description =
    { $count ->
        [one] Analysis is idle. { $count } function was deferred or failed. See analysis notes for details.
       *[other] Analysis is idle. { $count } functions were deferred or failed. See analysis notes for details.
    }
status-decoding-functions = Decoding functions: { $done } of { $total } done
status-paused-functions = Decoding paused: { $done } of { $total } functions done
status-resume-past-limit = Resume past the memory limit
status-resume-analysis = Resume analysis
status-pause-analysis = Pause analysis
status-analysis-progress = Analysis progress

## Extensions and their runs. Extension and command names come from the extension, in its own
## language.

extension-range-reversed = The end of the range is before its start
extension-range-too-long = The range is longer than 16 MiB
# $id is the identifier of the extension, such as "example.callers".
extension-duplicate-id = Another extension already has the ID { $id }
# $reason is the system's explanation, in English.
extension-host-missing = Cannot start the extension host: { $reason }
# $reason is a technical explanation, in English.
extension-host-failed = The extension host stopped unexpectedly: { $reason }
# $reason is a technical explanation, in English.
extension-unsupported = This extension was built for another version of Kirin: { $reason }
# $reason is a technical explanation, in English.
extension-load-failed = The extension could not be loaded: { $reason }
# $reason is a technical explanation, in English, such as the extension's panic message.
extension-trapped = The extension crashed: { $reason }
# $reason is a technical explanation, in English.
extension-bad-manifest = The extension describes itself incorrectly: { $reason }
extension-out-of-memory = The extension ran out of memory
extension-timed-out = The extension took too long to load
extension-cancelled = The extension run was cancelled

## Sizes of memory and files. $size is a number that Kirin formats, such as "1.5".

size-bytes =
    { $count ->
        [one] 1 byte
       *[other] { $count } bytes
    }
size-kib = { $size } KiB
size-mib = { $size } MiB
size-gib = { $size } GiB
# An exact size. $hex is the same size in hexadecimal, such as 0x2000.
size-exact-bytes =
    { $count ->
        [one] 1 byte
       *[other] { $count } bytes ({ $hex })
    }
size-exact-kib = { $size } KiB ({ $hex } bytes)
size-exact-mib = { $size } MiB ({ $hex } bytes)

## How long ago something happened. These are inserted into sentences, so they start in
## lowercase.

time-just-now = just now
time-minutes-ago =
    { $count ->
        [one] 1 minute ago
       *[other] { $count } minutes ago
    }
time-hours-ago =
    { $count ->
        [one] 1 hour ago
       *[other] { $count } hours ago
    }
time-days-ago =
    { $count ->
        [one] 1 day ago
       *[other] { $count } days ago
    }

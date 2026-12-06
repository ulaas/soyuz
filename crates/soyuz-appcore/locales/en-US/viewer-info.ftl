# The info card viewer (family Info: certificates, keys, torrents, calendars, contacts). Owned by the info agent.
viewer-info-coming = The card viewer is on its way: this { $format } file will be summed up here.

## Viewer UI
viewer-info-filter-hint = Filter cards
viewer-info-no-matches = Nothing matches “{ $query }”.
viewer-info-copied = Copied
viewer-info-click-copy = Click to copy
viewer-info-open-link = Open link
viewer-info-source-title = Source text
viewer-info-sections = { $count ->
    [one] 1 card
   *[other] { $count } cards
}
viewer-info-more-in-viewer = { $count ->
    [one] 1 more card in the viewer
   *[other] { $count } more cards in the viewer
}

## Loading problems
viewer-info-empty = The file holds nothing this viewer can show.
viewer-info-bad-der = not a DER certificate, request, revocation list or public key
viewer-info-bad-blocks = { $count ->
    [one] 1 block could not be read.
   *[other] { $count } blocks could not be read.
}
viewer-info-bad-lines = { $count ->
    [one] 1 line is not a public key.
   *[other] { $count } lines are not public keys.
}
viewer-info-truncated = Only the first { $count } entries are shown.
viewer-info-no-info-dict = no info dictionary (not a torrent)
viewer-info-no-calendar = no VCALENDAR (not an iCalendar file)
viewer-info-no-cards = no VCARD (not a vCard file)
viewer-info-unreadable = (unreadable)
viewer-info-more = … and { $count } more
viewer-info-bytes = { $count ->
    [one] 1 byte
   *[other] { $count } bytes
}
viewer-info-yes = Yes
viewer-info-no = No
viewer-info-present = Present
viewer-info-unnamed = (no name)
viewer-info-untitled = (no title)
viewer-info-empty-name = (empty)

## Certificates and keys
viewer-info-cert-n = { $n } of { $total } · { $name }
viewer-info-issued-by-n = Issued by certificate { $n } in this file
viewer-info-self-signed = Self-signed (issuer is the subject)
viewer-info-private-key = Private key
viewer-info-private-hidden = [private key, not shown]
viewer-info-private-warning = This file contains a private key. Keep it secret.
viewer-info-public-key = Public key
viewer-info-encrypted = Encrypted with a passphrase
viewer-info-not-encrypted = Not encrypted
viewer-info-badge-valid = Valid
viewer-info-badge-soon = Expires soon
viewer-info-badge-expired = Expired
viewer-info-badge-not-yet = Not yet valid
viewer-info-badge-request = Request
viewer-info-badge-crl = Revocation list
viewer-info-badge-ssh-cert = Certificate
viewer-info-status-valid = { $days ->
    [one] Valid, 1 day left
   *[other] Valid, { $days } days left
}
viewer-info-status-soon = { $days ->
    [0] Expires within a day
    [one] Expires in 1 day
   *[other] Expires in { $days } days
}
viewer-info-status-expired = { $days ->
    [0] Expired today
    [one] Expired 1 day ago
   *[other] Expired { $days } days ago
}
viewer-info-status-not-yet = { $days ->
    [0] Becomes valid within a day
    [one] Becomes valid in 1 day
   *[other] Becomes valid in { $days } days
}
viewer-info-warn-expired = This certificate has expired.
viewer-info-warn-not-yet = This certificate is not valid yet.
viewer-info-warn-weak = Weak key or signature algorithm.
viewer-info-warn-crl-stale = The next update date has passed: this list is out of date.
viewer-info-key-rsa = { $name } { $bits } bits (exponent { $exponent })
viewer-info-key-bits = { $name } { $bits } bits
viewer-info-key-sk = { $name } on a security key
viewer-info-ca = Certificate authority
viewer-info-ca-path = Certificate authority, path length ≤ { $n }
viewer-info-end-entity = End entity (not a CA)
viewer-info-critical = Critical
viewer-info-email = Email
viewer-info-other-name = Other name
viewer-info-ca-issuers = CA issuers
viewer-info-ku-digital-signature = Digital signature
viewer-info-ku-non-repudiation = Non-repudiation
viewer-info-ku-key-encipherment = Key encipherment
viewer-info-ku-data-encipherment = Data encipherment
viewer-info-ku-key-agreement = Key agreement
viewer-info-ku-cert-sign = Certificate signing
viewer-info-ku-crl-sign = CRL signing
viewer-info-ku-encipher-only = Encipher only
viewer-info-ku-decipher-only = Decipher only
viewer-info-eku-server = TLS server authentication
viewer-info-eku-client = TLS client authentication
viewer-info-eku-code = Code signing
viewer-info-eku-email = Email protection
viewer-info-eku-time = Time stamping
viewer-info-eku-ocsp = OCSP signing
viewer-info-eku-any = Any purpose
viewer-info-k-subject = Subject
viewer-info-k-issuer = Issuer
viewer-info-k-status = Status
viewer-info-k-valid-from = Valid from
viewer-info-k-valid-until = Valid until
viewer-info-k-serial = Serial number
viewer-info-k-version = Version
viewer-info-k-public-key = Public key
viewer-info-k-key-sha256 = Public key SHA-256
viewer-info-k-signature = Signature algorithm
viewer-info-k-san = Alternative names
viewer-info-k-basic-constraints = Basic constraints
viewer-info-k-key-usage = Key usage
viewer-info-k-eku = Extended key usage
viewer-info-k-ski = Subject key ID
viewer-info-k-aki = Authority key ID
viewer-info-k-crl-dp = CRL distribution points
viewer-info-k-aia = Authority information access
viewer-info-k-policies = Certificate policies
viewer-info-k-other-ext = Other extensions
viewer-info-k-sha256 = SHA-256 fingerprint
viewer-info-k-sha1 = SHA-1 fingerprint
viewer-info-k-chain = Chain
viewer-info-k-attribute = Attribute
viewer-info-k-this-update = Issued
viewer-info-k-next-update = Next update
viewer-info-k-revoked = Revoked certificates
viewer-info-k-revoked-serials = Revoked serials
viewer-info-k-certificates = Certificates
viewer-info-k-type = Type
viewer-info-k-protection = Protection
viewer-info-k-bits = Bits
viewer-info-k-fingerprint = Fingerprint
viewer-info-k-comment = Comment
viewer-info-k-options = Options
viewer-info-k-algorithm = Algorithm
viewer-info-k-keys = Keys

## Torrents
viewer-info-trackers = Trackers
viewer-info-trackerless = None (DHT and peer exchange only)
viewer-info-tier = Tier { $n }
viewer-info-web-seed = Web seed
viewer-info-files-title = { $count ->
    [one] 1 file
   *[other] { $count } files
}
viewer-info-bt-v1 = BitTorrent v1
viewer-info-bt-v2 = BitTorrent v2
viewer-info-bt-hybrid = BitTorrent v1 + v2 (hybrid)
viewer-info-warn-pieces = The piece hashes have an odd length.
viewer-info-k-name = Name
viewer-info-k-total-size = Total size
viewer-info-k-files = Files
viewer-info-k-padding-files = Padding files
viewer-info-k-piece-size = Piece size
viewer-info-k-pieces = Pieces
viewer-info-k-protocol = Protocol
viewer-info-k-hash-v1 = Info hash (v1)
viewer-info-k-hash-v2 = Info hash (v2)
viewer-info-k-info-hash = Info hash
viewer-info-k-magnet = Magnet link
viewer-info-k-private = Private
viewer-info-k-created-by = Created by
viewer-info-k-created = Created
viewer-info-k-source = Source
viewer-info-k-encoding = Encoding
viewer-info-k-dht-nodes = DHT nodes

## Calendars
viewer-info-calendar = Calendar
viewer-info-badge-past = Past
viewer-info-badge-repeats = Repeats
viewer-info-tz-utc = UTC, shown in local time
viewer-info-tz-converted = { $zone }, shown in local time
viewer-info-tz-as-written = { $zone }, shown as written (no zone rules in the file)
viewer-info-tz-floating = Floating (the same clock time everywhere)
viewer-info-span-days = { $n ->
    [one] 1 day
   *[other] { $n } days
}
viewer-info-span-hours = { $n } h
viewer-info-span-minutes = { $n } min
viewer-info-rr-daily = { $n ->
    [one] Every day
   *[other] Every { $n } days
}
viewer-info-rr-weekly = { $n ->
    [one] Every week
   *[other] Every { $n } weeks
}
viewer-info-rr-monthly = { $n ->
    [one] Every month
   *[other] Every { $n } months
}
viewer-info-rr-yearly = { $n ->
    [one] Every year
   *[other] Every { $n } years
}
viewer-info-rr-hourly = { $n ->
    [one] Every hour
   *[other] Every { $n } hours
}
viewer-info-rr-minutely = { $n ->
    [one] Every minute
   *[other] Every { $n } minutes
}
viewer-info-rr-on = on { $list }
viewer-info-rr-on-day = on day { $list }
viewer-info-rr-in = in { $list }
viewer-info-rr-last = the last { $day }
viewer-info-rr-nth = the { $n ->
    [1] first
    [2] second
    [3] third
    [4] fourth
   *[other] fifth
    } { $day }
viewer-info-rr-nth-last = the { $n ->
    [2] second
    [3] third
    [4] fourth
   *[other] fifth
    } to last { $day }
viewer-info-rr-count = { $n ->
    [one] once
   *[other] { $n } times
}
viewer-info-rr-until = until { $date }
viewer-info-dates = { $count ->
    [one] 1 date
   *[other] { $count } dates
}
viewer-info-st-confirmed = Confirmed
viewer-info-st-tentative = Tentative
viewer-info-st-cancelled = Cancelled
viewer-info-st-completed = Completed
viewer-info-st-needs-action = Needs action
viewer-info-st-in-process = In progress
viewer-info-prio-high = High
viewer-info-prio-medium = Medium
viewer-info-prio-low = Low
viewer-info-alarm-at-start = At the start
viewer-info-alarm-before = { $time } before
viewer-info-alarm-after = { $time } after
viewer-info-k-starts = Starts
viewer-info-k-ends = Ends
viewer-info-k-all-day = All day
viewer-info-k-duration = Duration
viewer-info-k-time-zone = Time zone
viewer-info-k-location = Location
viewer-info-k-repeats = Repeats
viewer-info-k-exceptions = Skipped
viewer-info-k-organizer = Organizer
viewer-info-k-attendees = Attendees
viewer-info-k-url = Link
viewer-info-k-description = Description
viewer-info-k-categories = Categories
viewer-info-k-reminder = Reminder
viewer-info-k-due = Due
viewer-info-k-completed = Completed
viewer-info-k-progress = Progress
viewer-info-k-priority = Priority
viewer-info-k-product = Made with
viewer-info-k-method = Method
viewer-info-k-events = Events
viewer-info-k-todos = To-dos
viewer-info-k-range = Dates
viewer-info-k-next = Next

## Contacts
viewer-info-type-home = home
viewer-info-type-work = work
viewer-info-type-mobile = mobile
viewer-info-type-fax = fax
viewer-info-type-pager = pager
viewer-info-type-main = main
viewer-info-type-preferred = preferred
viewer-info-type-other = other
viewer-info-photo-skipped = Not shown (too large or not a picture)
viewer-info-k-nickname = Nickname
viewer-info-k-organization = Organization
viewer-info-k-job-title = Job title
viewer-info-k-role = Role
viewer-info-k-phone = Phone
viewer-info-k-email = Email
viewer-info-k-address = Address
viewer-info-k-birthday = Birthday
viewer-info-k-anniversary = Anniversary
viewer-info-k-chat = Chat
viewer-info-k-note = Note
viewer-info-k-photo = Photo
viewer-info-k-contacts = Contacts
viewer-info-k-first = First
viewer-info-k-vcard-version = vCard version

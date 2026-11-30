# Print an optspec for argparse to handle cmd's options that are independent of any subcommand.
function __fish_siftshot_global_optspecs
    string join \n h/help V/version
end

function __fish_siftshot_needs_command
    # Figure out if the current invocation already has a command.
    set -l cmd (commandline -opc)
    set -e cmd[1]
    argparse -s (__fish_siftshot_global_optspecs) -- $cmd 2>/dev/null
    or return
    if set -q argv[1]
        # Also print the command, so this can be used to figure out what it is.
        echo $argv[1]
        return 1
    end
    return 0
end

function __fish_siftshot_using_subcommand
    set -l cmd (__fish_siftshot_needs_command)
    test -z "$cmd"
    and return 1
    contains -- $cmd[1] $argv
end

complete -c siftshot -n "__fish_siftshot_needs_command" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c siftshot -n "__fish_siftshot_needs_command" -s V -l version -d 'Print version'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "import" -d 'Import a card (auto-detected if SOURCE is omitted) or any folder. --photos/--videos and the RAW/JPEG/sidecar switches apply to this run only; --save remembers them as the app\'s settings'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "organize" -d 'Move an existing folder (e.g. an old DCIM dump) into the dated library layout. Duplicates already in the library are left where they are and reported'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "merge" -d 'Merge old camera dumps (100MSDCF, DCIM…) into the library, exports beside it, keeping a Lightroom Classic catalog pointing at everything that moves'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "cull" -d 'Find stacks (bursts, brackets), blurry frames, misfires, closed eyes and soft faces in a folder; suggest picks (suggestions only: your own flags, stars and labels are listed beside them)'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "coverage" -d 'Who must appear in a shoot and who has no sharp, eyes-open keeper yet (People\'s names, the cull\'s eyes and focus, your picks). DAY is a library day folder; without --names, its saved list'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "stack" -d 'Stack photos by hand (the first, or --top, stands for them); they leave any stack they were in'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "unstack" -d 'Take photos out of their stacks (yours, a burst, a tool\'s); they stay out of automatic stacks'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "clocks" -d 'Camera clocks: line up a second body from one moment both saw, so bursts and culling work across cameras'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "profile" -d 'Your culling profile (the taste model suggestions follow): show it, reset it, save it to a file or use one from another computer or a second shooter. One file, no account'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "dust" -d 'Find sensor dust: per camera body, specks that stay put across a day\'s photos (smooth areas only). DIR is a day folder or a library (every day in it). Results are cached in the library\'s .siftshot'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "picks" -d 'Trace exports back to their originals (your picks), report per shoot / per day, and save the export record the taste model learns from'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "search" -d 'Search the library as the app\'s search box does: "sharp picks of Anna at the beach, 85mm, 2025" is read into filters (people, flags, stars, labels, dates, camera, focal length, sharp) and words, found in names, keywords, captions, places and text in the picture, then by what the pictures look like (the AI, when installed)'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "similar" -d 'Shots that look like a photo, or with --duplicates near-duplicates across the library (alike and taken close together), each group with the one to keep'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "collections" -d 'Collections: saved queries over flags, stars, labels, dates, camera, lens, text, people, and hand-picked lists (Lightroom\'s collections arrive as those)'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "duplicates" -d 'The same photo in several places: exact copies (by content) across the library, every other catalogued library that\'s plugged in, and the folders or cards given; with --near, also look-alikes taken close together in the library (needs the AI index). Shows only: nothing is ever deleted'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "stats" -d 'What the library was shot with and what was kept: cameras, lenses and focal lengths by photo count, each with its keep rate (picks among flagged photos). From the catalog; reads no photo'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "catalog" -d 'Refresh the library\'s catalog (kept off the drive, for browsing it unplugged), or with --offline list the libraries that aren\'t plugged in'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "reattach" -d 'Find photos moved or renamed outside Siftshot (Finder, Explorer) and carry their edits, marks, faces and the rest to where they are now. Exact matches by content only; the app and `catalog` do this by themselves'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "keywords" -d 'Keywords (hierarchical: "Places|Sydney") and IPTC fields of photos, written to their Lightroom sidecars'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "mark" -d 'Set your own marks on photos (what P/X, 0–5 and the colour keys do in the app): a flag, stars, a colour label. The cull\'s suggestions are never marks; this is how a script acts on them'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "completions" -d 'Print a shell completion script (bash, zsh, fish, powershell) to stdout, e.g. `siftshot completions zsh > ~/.zfunc/_siftshot`'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "index" -d 'Local AI: embed the library (SigLIP 2), learn your taste from your exports and flags, tag photos'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "exports-reorg" -d 'File exports as {year}/{date} {Shoot}/… (dates from the photos) and optionally name library days after the shoots exported from them. Lightroom is kept in sync'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "watch" -d 'Wait for a camera card in the terminal and offer to import it (what the tray does)'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "tether" -d 'Receive shots as you take them and file them like a card import, from the source chosen in Settings (or --source): the camera\'s FTP transfer (Wi-Fi, LAN, USB-LAN), a camera plugged in over USB (Windows, macOS), or a phone running Shutterdrop (pair it with `siftshot phone pair`)'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "phone" -d 'Phones as a tether source (Shutterdrop on iOS or Android): pairing and the paired phones'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "segment" -d 'A day\'s segments: numbered sub-folders ("01 Ceremony", "02") started while tethered, named now or later'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "export" -d 'Export photos (or the picks under a folder) to JPEGs in a folder, as the Export sheet does: each with its edit, at a size, with your watermarks that are on (unless --no-watermark). Never changes the photos or their edits'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "watermark" -d 'Your watermarks: set once (PNG, JPEG or SVG logos, or a line of text, each in its corner), laid by Export and Publish while on'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "config" -d 'Show the saved settings and where they live (passwords and keys left out)'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "sync" -d 'Main library ⇄ travel machine over the home network (see `siftshot sync --help`)'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "components" -d 'Check for (and with --install, fetch) the latest ffmpeg, AI runtime (CUDA on NVIDIA), AI model, lens profiles, face and People models and uv. Without --install nothing changes'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "lens" -d 'Your lens profiles: Adobe .lcp files from a lens maker, for lenses the lens database doesn\'t know. A matching one corrects before the file\'s own data and the lens database'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "info" -d 'Show what siftshot reads from files: kind, shot time and where it came from, the lens and its correction; for a folder, the lenses its photos were shot with'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "tools" -d 'External tools that follow Siftshot\'s tool contract (clean-backdrop, …): list, describe, install, run, check'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "publish" -d 'Publish photos to a website: Nexxara galleries (sign in, list galleries, upload picks with their metadata)'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "places" -d 'Where photos were taken: place names from GPS, offline (GeoNames), and tagging photos with them'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "people" -d 'People: faces recognised and grouped into persons, all on this computer (see `siftshot people --help`)'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "xmp" -d 'Write your flags and edits into the XMP sidecars Lightroom Classic reads (a library or a folder in one)'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "lightroom" -d 'Lightroom Classic: bring a catalog\'s folders, collections, flags, stars, labels, keywords and captions into a Siftshot library (the catalog is only read, never changed)'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "edit" -d 'The develop settings a photo starts from: Siftshot\'s edit, else Lightroom\'s basic tone, white balance and crop read back from its sidecar (saved as Siftshot\'s only once you edit). Reads only'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "look" -d 'Editing as an agent: small previews of photos as they look now (their edit, cropped) in a temporary folder, with each frame\'s crop, subjects (the owner\'s marks, else detected faces, mapped into the cropped frame), exposure stats and any suggestion. Reads only'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "suggest-edit" -d 'Store a suggested edit for a photo: the colour and subject half (exposure, white balance, blacks, highlight roll-off, purple/skin, vibrance, the subject mask, pop and sheen), never its crop. The owner applies or dismisses it in the library'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "render" -d 'Render a photo with its edit (or, with --suggested, its suggestion applied) to a JPEG, to check it'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "suggestions" -d 'The suggested edits in a day folder (stale ones said: the crop changed since). Reads only'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "apply-suggestion" -d 'Apply suggested edits: each merged into its photo\'s edit (the owner\'s crop kept), as one change'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "dismiss-suggestion" -d 'Forget suggested edits'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "subjects" -d 'The subjects marked by hand on a photo (in its cropped frame), or set them with --set. They win over detected faces for look and suggest-edit --auto'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "editors" -d 'The photo editors Siftshot can hand photos to (Lightroom Classic, LightCraft) and where they are installed'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "open-in" -d 'Open photos in Lightroom Classic or LightCraft, when installed'
complete -c siftshot -n "__fish_siftshot_needs_command" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand import" -l photos -d 'Photo library folder for this run (--save keeps it as the app\'s)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand import" -l videos -d 'Video library folder for this run (--save keeps it as the app\'s)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand import" -l video-event -d 'Name the new video day folders after the event, e.g. "Beach Wedding - Byron Bay" → 2026/2026-11-21 Beach Wedding - Byron Bay. Prefix "YYYY-MM-DD=" to name one day only (repeatable). Photos keep plain dated folders' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand import" -l no-photos -d 'Skip photos this time'
complete -c siftshot -n "__fish_siftshot_using_subcommand import" -l no-videos -d 'Skip videos this time'
complete -c siftshot -n "__fish_siftshot_using_subcommand import" -l raw-only -d 'RAW only: leave camera JPEGs that have a RAW twin'
complete -c siftshot -n "__fish_siftshot_using_subcommand import" -l jpeg -d 'Keep camera JPEGs next to RAWs'
complete -c siftshot -n "__fish_siftshot_using_subcommand import" -l no-sidecars -d 'Don\'t copy Sony video XML sidecars'
complete -c siftshot -n "__fish_siftshot_using_subcommand import" -l save -d 'Remember --photos, --videos and the RAW/JPEG/sidecar switches as the app\'s settings'
complete -c siftshot -n "__fish_siftshot_using_subcommand import" -s n -l dry-run -d 'Show what would happen; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand import" -s y -l yes -d 'Don\'t ask "are you sure?" (needed without a terminal when Settings asks to confirm)'
complete -c siftshot -n "__fish_siftshot_using_subcommand import" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand import" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand organize" -l photos -d 'Photo library folder for this run (--save keeps it as the app\'s)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand organize" -l videos -d 'Video library folder for this run (--save keeps it as the app\'s)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand organize" -l video-event -d 'Name the new video day folders after the event, e.g. "Beach Wedding - Byron Bay" → 2026/2026-11-21 Beach Wedding - Byron Bay. Prefix "YYYY-MM-DD=" to name one day only (repeatable). Photos keep plain dated folders' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand organize" -l recursive -d 'Also take files from subfolders (off by default so curated folders stay put)'
complete -c siftshot -n "__fish_siftshot_using_subcommand organize" -l no-photos -d 'Skip photos this time'
complete -c siftshot -n "__fish_siftshot_using_subcommand organize" -l no-videos -d 'Skip videos this time'
complete -c siftshot -n "__fish_siftshot_using_subcommand organize" -l raw-only -d 'RAW only: leave camera JPEGs that have a RAW twin'
complete -c siftshot -n "__fish_siftshot_using_subcommand organize" -l jpeg -d 'Keep camera JPEGs next to RAWs'
complete -c siftshot -n "__fish_siftshot_using_subcommand organize" -l no-sidecars -d 'Don\'t copy Sony video XML sidecars'
complete -c siftshot -n "__fish_siftshot_using_subcommand organize" -l save -d 'Remember --photos, --videos and the RAW/JPEG/sidecar switches as the app\'s settings'
complete -c siftshot -n "__fish_siftshot_using_subcommand organize" -s n -l dry-run -d 'Show what would move; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand organize" -s y -l yes -d 'Don\'t ask "are you sure?"'
complete -c siftshot -n "__fish_siftshot_using_subcommand organize" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand organize" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand merge" -l scan -d 'Search these folders for camera dumps (e.g. --scan D:\\Photos --scan F:\\Photos)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand merge" -l dump -d 'Add a specific dump folder' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand merge" -l named -d 'Folders of originals that aren\'t camera dumps (e.g. phone shots in "Sam"); their day folders keep the folder\'s name' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand merge" -l exports-from -d 'Folders of exports to move under the exports folder as they are' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand merge" -l library -d 'Library for originals (default: <first --scan>\\Library)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand merge" -l exports -d 'Folder for exports (default: next to the library, \\Exports)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand merge" -l lightroom -d 'Lightroom Classic catalog (.lrcat) to keep in sync' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand merge" -l undo -d 'Undo a merge using its log' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand merge" -l verbose -d 'List every planned move'
complete -c siftshot -n "__fish_siftshot_using_subcommand merge" -s n -l dry-run -d 'Show the plan; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand merge" -s y -l yes -d 'Don\'t ask "are you sure?"'
complete -c siftshot -n "__fish_siftshot_using_subcommand merge" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand merge" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand cull" -l no-faces -d 'Skip the face checks (closed eyes, soft faces)'
complete -c siftshot -n "__fish_siftshot_using_subcommand cull" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand cull" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand coverage" -l names -d 'The names, comma-separated or one per line ("Ann, Ben, Grandma")' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand coverage" -l save -d 'Keep --names as the day\'s list'
complete -c siftshot -n "__fish_siftshot_using_subcommand coverage" -s n -l dry-run -d 'With --save: check the names, keep nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand coverage" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand coverage" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand stack" -l top -d 'The photo that stands for the stack (default: the first)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand stack" -s n -l dry-run -d 'Say what would be stacked; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand stack" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand stack" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand unstack" -s n -l dry-run -d 'Say what would be unstacked; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand unstack" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand unstack" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and not __fish_seen_subcommand_from list match reset help" -l library -d 'The library (default: the one the first photo is in, else the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and not __fish_seen_subcommand_from list match reset help" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and not __fish_seen_subcommand_from list match reset help" -f -a "list" -d 'List each body\'s offset'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and not __fish_seen_subcommand_from list match reset help" -f -a "match" -d 'REFERENCE and OTHER show the same moment from two bodies: OTHER\'s body clock is moved to match'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and not __fish_seen_subcommand_from list match reset help" -f -a "reset" -d 'Forget every offset (each camera\'s times as it wrote them). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and not __fish_seen_subcommand_from list match reset help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from list" -l library -d 'The library (default: the one the first photo is in, else the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from list" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from match" -l library -d 'The library (default: the one the first photo is in, else the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from match" -s n -l dry-run -d 'Work out the offset; keep nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from match" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from match" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from reset" -l library -d 'The library (default: the one the first photo is in, else the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from reset" -s n -l dry-run -d 'Say what would be forgotten; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from reset" -s y -l yes -d 'Don\'t ask "are you sure?"'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from reset" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from reset" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from help" -f -a "list" -d 'List each body\'s offset'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from help" -f -a "match" -d 'REFERENCE and OTHER show the same moment from two bodies: OTHER\'s body clock is moved to match'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from help" -f -a "reset" -d 'Forget every offset (each camera\'s times as it wrote them). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand clocks; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and not __fish_seen_subcommand_from show reset export import learn help" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and not __fish_seen_subcommand_from show reset export import learn help" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and not __fish_seen_subcommand_from show reset export import learn help" -f -a "show" -d 'Show the profile: its file, what it learned from, whether it\'s learning'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and not __fish_seen_subcommand_from show reset export import learn help" -f -a "reset" -d 'Forget what it learned: it learns again only from picks made from now on. Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and not __fish_seen_subcommand_from show reset export import learn help" -f -a "export" -d 'Save the profile to FILE'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and not __fish_seen_subcommand_from show reset export import learn help" -f -a "import" -d 'Use the profile in FILE instead of this library\'s (it stays as it is until learning is switched on). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and not __fish_seen_subcommand_from show reset export import learn help" -f -a "learn" -d 'Learn from this library\'s picks (on) or keep the profile as it is (off)'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and not __fish_seen_subcommand_from show reset export import learn help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from show" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from show" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from show" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from reset" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from reset" -s n -l dry-run -d 'Say what would be forgotten; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from reset" -s y -l yes -d 'Don\'t ask "are you sure?"'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from reset" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from reset" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from export" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from export" -s n -l dry-run -d 'Check there\'s a profile to save; write nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from export" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from export" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from import" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from import" -s n -l dry-run -d 'Check the file; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from import" -s y -l yes -d 'Don\'t ask "are you sure?"'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from import" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from import" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from learn" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from learn" -s n -l dry-run -d 'Say what would change; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from learn" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from learn" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from help" -f -a "show" -d 'Show the profile: its file, what it learned from, whether it\'s learning'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from help" -f -a "reset" -d 'Forget what it learned: it learns again only from picks made from now on. Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from help" -f -a "export" -d 'Save the profile to FILE'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from help" -f -a "import" -d 'Use the profile in FILE instead of this library\'s (it stays as it is until learning is switched on). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from help" -f -a "learn" -d 'Learn from this library\'s picks (on) or keep the profile as it is (off)'
complete -c siftshot -n "__fish_siftshot_using_subcommand profile; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand dust" -l state -d 'Keep the cache in this folder instead of the library\'s .siftshot' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand dust" -l sheet -d 'Write an HTML sheet of every speck before and after removal into DIR (saves nothing)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand dust" -l no-save -d 'Write no cache'
complete -c siftshot -n "__fish_siftshot_using_subcommand dust" -l remove -d 'Take the dust out: save each photo\'s spots in its edit (spots placed by hand stay). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand dust" -s n -l dry-run -d 'With --remove: say how many spots would go into which photos; change no edit'
complete -c siftshot -n "__fish_siftshot_using_subcommand dust" -s y -l yes -d 'With --remove: don\'t ask'
complete -c siftshot -n "__fish_siftshot_using_subcommand dust" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand dust" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand picks" -l library -d 'The photo library' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand picks" -l exports -d 'The exports folder' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand picks" -l out -d 'Also write the full match list as JSON to this file' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand picks" -s n -l dry-run -d 'Report only; don\'t save the export record'
complete -c siftshot -n "__fish_siftshot_using_subcommand picks" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand picks" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand search" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand search" -l limit -d 'At most this many results' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand search" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand search" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand similar" -l limit -d 'At most this many results' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand similar" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand similar" -l window -d 'Duplicates: compare shots taken at most this many seconds apart' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand similar" -l min -d 'Duplicates: how alike (cosine, 0–1)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand similar" -l duplicates -d 'Near-duplicates across the library instead of shots like FILE'
complete -c siftshot -n "__fish_siftshot_using_subcommand similar" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand similar" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and not __fish_seen_subcommand_from list add show remove help" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and not __fish_seen_subcommand_from list add show remove help" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and not __fish_seen_subcommand_from list add show remove help" -f -a "list" -d 'List saved collections'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and not __fish_seen_subcommand_from list add show remove help" -f -a "add" -d 'Save a collection (replaces one of the same name)'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and not __fish_seen_subcommand_from list add show remove help" -f -a "show" -d 'The shots in a collection (by name or id), or in an unsaved query'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and not __fish_seen_subcommand_from list add show remove help" -f -a "remove" -d 'Delete a collection (by name or id)'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and not __fish_seen_subcommand_from list add show remove help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from list" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from list" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -l flag -d 'Flag: pick, reject or none (repeat for any of them)' -r -f -a "pick\t''
reject\t''
none\t''"
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -l stars -d 'At least this many stars (1–5)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -l label -d 'Colour label (repeat for any of them)' -r -f -a "red\t''
yellow\t''
green\t''
blue\t''
purple\t''
none\t''"
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -l from -d 'Shot on or after (YYYY-MM-DD)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -l to -d 'Shot on or before (YYYY-MM-DD)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -l camera -d 'Camera model (repeat for any of them)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -l lens -d 'Lens name (repeat for any of them; "Unknown lens" for photos without one)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -l folder -d 'Part of the folder name' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -l keyword -d 'Keywords, any of them (a parent takes its children: "Places" matches "Places|Sydney")' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -l words -d 'Words to find in day/segment names, file names, keywords, captions, places and text in the picture' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -l text -d 'A phrase the picture should look like ("kids on the beach"; the AI)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -l person -d 'A person, by number (`people list`) or name; everyone named must be in the photo' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -l sharp -d 'Only photos the cull found sharp'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -s n -l dry-run -d 'Show what would be saved; save nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from add" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -l flag -d 'Flag: pick, reject or none (repeat for any of them)' -r -f -a "pick\t''
reject\t''
none\t''"
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -l stars -d 'At least this many stars (1–5)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -l label -d 'Colour label (repeat for any of them)' -r -f -a "red\t''
yellow\t''
green\t''
blue\t''
purple\t''
none\t''"
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -l from -d 'Shot on or after (YYYY-MM-DD)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -l to -d 'Shot on or before (YYYY-MM-DD)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -l camera -d 'Camera model (repeat for any of them)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -l lens -d 'Lens name (repeat for any of them; "Unknown lens" for photos without one)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -l folder -d 'Part of the folder name' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -l keyword -d 'Keywords, any of them (a parent takes its children: "Places" matches "Places|Sydney")' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -l words -d 'Words to find in day/segment names, file names, keywords, captions, places and text in the picture' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -l text -d 'A phrase the picture should look like ("kids on the beach"; the AI)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -l person -d 'A person, by number (`people list`) or name; everyone named must be in the photo' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -l sharp -d 'Only photos the cull found sharp'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from show" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from remove" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from remove" -s n -l dry-run -d 'Say which would go; delete nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from remove" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from remove" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from help" -f -a "list" -d 'List saved collections'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from help" -f -a "add" -d 'Save a collection (replaces one of the same name)'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from help" -f -a "show" -d 'The shots in a collection (by name or id), or in an unsaved query'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from help" -f -a "remove" -d 'Delete a collection (by name or id)'
complete -c siftshot -n "__fish_siftshot_using_subcommand collections; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand duplicates" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand duplicates" -l near -d 'Also look-alikes taken close together (needs the AI index)'
complete -c siftshot -n "__fish_siftshot_using_subcommand duplicates" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand duplicates" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand stats" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand stats" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand stats" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand catalog" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand catalog" -l offline -d 'List the catalogued libraries that aren\'t plugged in, instead'
complete -c siftshot -n "__fish_siftshot_using_subcommand catalog" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand catalog" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand reattach" -l library -d 'The library (default: the saved photo library)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand reattach" -s n -l dry-run -d 'Show what would be reattached; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand reattach" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand reattach" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -l add -d 'Add this keyword (repeatable; "Places|Sydney" for a hierarchy)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -l remove -d 'Remove this keyword (repeatable; any case)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -l title -d 'IPTC title ("" clears it)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -l caption -d 'Caption / description ("" clears it)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -l headline -d 'Headline ("" clears it)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -l creator -d 'Creator ("" clears it)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -l copyright -d 'Copyright notice ("" clears it)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -l location -d 'Sublocation (IPTC Location; "" clears it)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -l city -d 'City ("" clears it)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -l state -d 'State or province ("" clears it)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -l country -d 'Country ("" clears it)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -l country-code -d 'ISO country code ("AU")' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -l clear -d 'Remove every keyword first'
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -s n -l dry-run -d 'Show what each photo would have; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand keywords" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand mark" -l flag -d 'pick, reject or none (clears it)' -r -f -a "pick\t''
reject\t''
none\t''"
complete -c siftshot -n "__fish_siftshot_using_subcommand mark" -l stars -d '0 (clears) to 5 stars' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand mark" -l label -d 'Red, Yellow, Green, Blue, Purple or none (clears it)' -r -f -a "red\t''
yellow\t''
green\t''
blue\t''
purple\t''
none\t''"
complete -c siftshot -n "__fish_siftshot_using_subcommand mark" -s n -l dry-run -d 'Show what would change; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand mark" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand mark" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand completions" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand completions" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand index" -l exports -d 'Exports folder: your exported photos are your picks' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand index" -l limit -d 'Embed at most this many new shots this run' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand index" -l tag -d 'Print tags for these files afterwards' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand index" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand index" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand exports-reorg" -l exports -d 'The exports folder' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand exports-reorg" -l library -d 'The photo library' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand exports-reorg" -l lightroom -d 'Lightroom Classic catalog (.lrcat) to keep in sync' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand exports-reorg" -l name-days -d 'Also rename unnamed library day folders after their shoot ("2025-06-06 Afro Kiz Festival")'
complete -c siftshot -n "__fish_siftshot_using_subcommand exports-reorg" -l verbose -d 'List every planned move'
complete -c siftshot -n "__fish_siftshot_using_subcommand exports-reorg" -s n -l dry-run -d 'Show the plan; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand exports-reorg" -s y -l yes -d 'Don\'t ask "are you sure?"'
complete -c siftshot -n "__fish_siftshot_using_subcommand exports-reorg" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand exports-reorg" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand watch" -s y -l yes -d 'Import each new card without asking'
complete -c siftshot -n "__fish_siftshot_using_subcommand watch" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand watch" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand tether" -l port -d 'Port for the camera to connect to (saved; default 2121)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand tether" -l source -d 'Receive from this source this time (`"source"` under `tether` in the settings does it for good)' -r -f -a "ftp\t'The camera\'s FTP transfer'
usb\t'A camera plugged in over USB (Windows, macOS)'
phone\t'A phone running Shutterdrop'"
complete -c siftshot -n "__fish_siftshot_using_subcommand tether" -l show-password -d 'Print the FTP password (shown by default only on a terminal, never in --json)'
complete -c siftshot -n "__fish_siftshot_using_subcommand tether" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand tether" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and not __fish_seen_subcommand_from status pair forget help" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and not __fish_seen_subcommand_from status pair forget help" -f -a "status" -d 'The paired phones (name, when each last sent a shot), the port, and whether a code is shown'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and not __fish_seen_subcommand_from status pair forget help" -f -a "pair" -d 'Show a pairing code for Shutterdrop (6 digits, once, for 5 minutes); the receiver that\'s running (Siftshot with Phone chosen, or `siftshot tether --source phone`) accepts it'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and not __fish_seen_subcommand_from status pair forget help" -f -a "forget" -d 'Forget a paired phone (by name or id), or every one with --all: its shots are refused until it pairs again. Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and not __fish_seen_subcommand_from status pair forget help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and __fish_seen_subcommand_from status" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and __fish_seen_subcommand_from status" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and __fish_seen_subcommand_from pair" -s n -l dry-run -d 'Say what would happen; show no code'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and __fish_seen_subcommand_from pair" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and __fish_seen_subcommand_from pair" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and __fish_seen_subcommand_from forget" -l all -d 'Every paired phone'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and __fish_seen_subcommand_from forget" -s n -l dry-run -d 'Say which phones would be forgotten; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and __fish_seen_subcommand_from forget" -s y -l yes -d 'Don\'t ask "are you sure?"'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and __fish_seen_subcommand_from forget" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and __fish_seen_subcommand_from forget" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and __fish_seen_subcommand_from help" -f -a "status" -d 'The paired phones (name, when each last sent a shot), the port, and whether a code is shown'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and __fish_seen_subcommand_from help" -f -a "pair" -d 'Show a pairing code for Shutterdrop (6 digits, once, for 5 minutes); the receiver that\'s running (Siftshot with Phone chosen, or `siftshot tether --source phone`) accepts it'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and __fish_seen_subcommand_from help" -f -a "forget" -d 'Forget a paired phone (by name or id), or every one with --all: its shots are refused until it pairs again. Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand phone; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand segment; and not __fish_seen_subcommand_from list rename help" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand segment; and not __fish_seen_subcommand_from list rename help" -f -a "list" -d 'List a day\'s segments'
complete -c siftshot -n "__fish_siftshot_using_subcommand segment; and not __fish_seen_subcommand_from list rename help" -f -a "rename" -d 'Name (or rename) segment NUMBER of a day: "02" → "02 Portraits - Botanic Garden". Lightroom is kept in sync'
complete -c siftshot -n "__fish_siftshot_using_subcommand segment; and not __fish_seen_subcommand_from list rename help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand segment; and __fish_seen_subcommand_from list" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand segment; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand segment; and __fish_seen_subcommand_from rename" -l name -d 'Its name ("Portraits")' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand segment; and __fish_seen_subcommand_from rename" -l place -d 'Its place ("Botanic Garden")' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand segment; and __fish_seen_subcommand_from rename" -s n -l dry-run -d 'Show the new folder name; rename nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand segment; and __fish_seen_subcommand_from rename" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand segment; and __fish_seen_subcommand_from rename" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand segment; and __fish_seen_subcommand_from help" -f -a "list" -d 'List a day\'s segments'
complete -c siftshot -n "__fish_siftshot_using_subcommand segment; and __fish_seen_subcommand_from help" -f -a "rename" -d 'Name (or rename) segment NUMBER of a day: "02" → "02 Portraits - Botanic Garden". Lightroom is kept in sync'
complete -c siftshot -n "__fish_siftshot_using_subcommand segment; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand export" -l picks -d 'Also the photos picked under this folder (a day, a segment or a library)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand export" -l out -d 'The folder the JPEGs go to (made if missing)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand export" -l size -d 'full, web (2560 px), sharing (2048) or a long edge in pixels' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand export" -l quality -d 'JPEG quality, 30 to 100' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand export" -l sharpen -d 'A light sharpen for screens after resizing'
complete -c siftshot -n "__fish_siftshot_using_subcommand export" -l no-watermark -d 'Leave your watermarks off'
complete -c siftshot -n "__fish_siftshot_using_subcommand export" -l replace -d 'Replace a file of the same name (default: keep both, `photo-2.jpg`)'
complete -c siftshot -n "__fish_siftshot_using_subcommand export" -l skip-existing -d 'Leave a file of the same name alone and skip that photo'
complete -c siftshot -n "__fish_siftshot_using_subcommand export" -s n -l dry-run -d 'Say what would be written; write nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand export" -s y -l yes -d 'Don\'t ask'
complete -c siftshot -n "__fish_siftshot_using_subcommand export" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand export" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and not __fish_seen_subcommand_from list add set remove clear help" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and not __fish_seen_subcommand_from list add set remove clear help" -f -a "list" -d 'Your watermarks (numbered), whether each is on, and where Siftshot keeps its copies'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and not __fish_seen_subcommand_from list add set remove clear help" -f -a "add" -d 'Add a watermark: a PNG (its transparency kept), JPEG or SVG (drawn sharp at each export\'s size), copied into Siftshot\'s data folder so deleting the original doesn\'t lose it; or --text. It\'s on (laid on every export and publish) unless --off'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and not __fish_seen_subcommand_from list add set remove clear help" -f -a "set" -d 'Switch a watermark (by name or number) on or off, or change how it looks'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and not __fish_seen_subcommand_from list add set remove clear help" -f -a "remove" -d 'Remove a watermark (by name or number). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and not __fish_seen_subcommand_from list add set remove clear help" -f -a "clear" -d 'Remove every watermark (exports and publishing go without). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and not __fish_seen_subcommand_from list add set remove clear help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from list" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from add" -l text -d 'A line of text instead of a picture ("© Ana Silva 2026")' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from add" -l name -d 'What to call it (default: the file\'s name, or the text)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from add" -l corner -d 'Where it sits: bottom-right (default), bottom-left, top-left, top-right or centre' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from add" -l size -d 'Its width as a share of the photo\'s width, 0.02 to 0.6 (default 0.15)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from add" -l opacity -d '0.05 to 1 (default 0.8)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from add" -l shadow -d 'A soft shadow under it, so it reads on light and dark parts'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from add" -l no-shadow -d 'No shadow'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from add" -l off -d 'Keep it, but off until switched on'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from add" -s n -l dry-run -d 'Say what would be added; copy and change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from add" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from add" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from set" -l corner -d 'Where it sits: bottom-right (default), bottom-left, top-left, top-right or centre' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from set" -l size -d 'Its width as a share of the photo\'s width, 0.02 to 0.6 (default 0.15)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from set" -l opacity -d '0.05 to 1 (default 0.8)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from set" -l on -d 'Lay it on exports and publishing'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from set" -l off -d 'Keep it, but don\'t lay it'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from set" -l shadow -d 'A soft shadow under it, so it reads on light and dark parts'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from set" -l no-shadow -d 'No shadow'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from set" -s n -l dry-run -d 'Say what would change; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from set" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from set" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from remove" -s n -l dry-run -d 'Say what would be removed; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from remove" -s y -l yes -d 'Don\'t ask'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from remove" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from remove" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from clear" -s n -l dry-run -d 'Say what would be removed; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from clear" -s y -l yes -d 'Don\'t ask'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from clear" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from clear" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from help" -f -a "list" -d 'Your watermarks (numbered), whether each is on, and where Siftshot keeps its copies'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from help" -f -a "add" -d 'Add a watermark: a PNG (its transparency kept), JPEG or SVG (drawn sharp at each export\'s size), copied into Siftshot\'s data folder so deleting the original doesn\'t lose it; or --text. It\'s on (laid on every export and publish) unless --off'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from help" -f -a "set" -d 'Switch a watermark (by name or number) on or off, or change how it looks'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from help" -f -a "remove" -d 'Remove a watermark (by name or number). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from help" -f -a "clear" -d 'Remove every watermark (exports and publishing go without). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand watermark; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand config" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand config" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and not __fish_seen_subcommand_from status role serve pair push help" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and not __fish_seen_subcommand_from status role serve pair push help" -f -a "status" -d 'Show this computer\'s role, its main library / travel machines, and main libraries on the network'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and not __fish_seen_subcommand_from status role serve pair push help" -f -a "role" -d 'Make this computer the main library (others send to it) or a travel machine, or neither'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and not __fish_seen_subcommand_from status role serve pair push help" -f -a "serve" -d 'Main library: serve travel machines (and show a pairing code) until Ctrl+C'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and not __fish_seen_subcommand_from status role serve pair push help" -f -a "pair" -d 'Travel machine: pair with a main library using the code it shows'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and not __fish_seen_subcommand_from status role serve pair push help" -f -a "push" -d 'Travel machine: send everything new to the main library, then (if you say so) free the space'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and not __fish_seen_subcommand_from status role serve pair push help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from status" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from status" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from role" -s n -l dry-run -d 'Show what would change; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from role" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from role" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from serve" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from serve" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from pair" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from pair" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from push" -l then -d 'Then free this machine\'s verified copies: free, recent, or keep. Without it, a terminal is asked; with no terminal nothing is freed' -r -f -a "free\t'Free every copy the main library has verified'
recent\t'Keep the most recent days (Settings › Sync "keep days"), free older ones'
keep\t'Keep everything'"
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from push" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from push" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from help" -f -a "status" -d 'Show this computer\'s role, its main library / travel machines, and main libraries on the network'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from help" -f -a "role" -d 'Make this computer the main library (others send to it) or a travel machine, or neither'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from help" -f -a "serve" -d 'Main library: serve travel machines (and show a pairing code) until Ctrl+C'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from help" -f -a "pair" -d 'Travel machine: pair with a main library using the code it shows'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from help" -f -a "push" -d 'Travel machine: send everything new to the main library, then (if you say so) free the space'
complete -c siftshot -n "__fish_siftshot_using_subcommand sync; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand components" -l only -d 'Only this component (an id from the list: ffmpeg, ai-runtime, ai-model, lensfun, face-models, …)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand components" -l install -d 'Download and install what\'s missing or out of date'
complete -c siftshot -n "__fish_siftshot_using_subcommand components" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand components" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and not __fish_seen_subcommand_from add-profile profiles remove-profile help" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and not __fish_seen_subcommand_from add-profile profiles remove-profile help" -f -a "add-profile" -d 'Add a lens profile (an Adobe .lcp, as lens makers ship them), copied into Siftshot\'s data folder. It\'s used for photos taken with that lens: a raw profile when developing from raw, a JPEG one for what the camera rendered'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and not __fish_seen_subcommand_from add-profile profiles remove-profile help" -f -a "profiles" -d 'Your lens profiles (numbered), what each covers, and where Siftshot keeps them'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and not __fish_seen_subcommand_from add-profile profiles remove-profile help" -f -a "remove-profile" -d 'Remove a lens profile file (by number or file name). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and not __fish_seen_subcommand_from add-profile profiles remove-profile help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and __fish_seen_subcommand_from add-profile" -s n -l dry-run -d 'Check it and say what would be added; copy nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and __fish_seen_subcommand_from add-profile" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and __fish_seen_subcommand_from add-profile" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and __fish_seen_subcommand_from profiles" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and __fish_seen_subcommand_from profiles" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and __fish_seen_subcommand_from remove-profile" -s n -l dry-run -d 'Say what would be removed; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and __fish_seen_subcommand_from remove-profile" -s y -l yes -d 'Don\'t ask'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and __fish_seen_subcommand_from remove-profile" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and __fish_seen_subcommand_from remove-profile" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and __fish_seen_subcommand_from help" -f -a "add-profile" -d 'Add a lens profile (an Adobe .lcp, as lens makers ship them), copied into Siftshot\'s data folder. It\'s used for photos taken with that lens: a raw profile when developing from raw, a JPEG one for what the camera rendered'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and __fish_seen_subcommand_from help" -f -a "profiles" -d 'Your lens profiles (numbered), what each covers, and where Siftshot keeps them'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and __fish_seen_subcommand_from help" -f -a "remove-profile" -d 'Remove a lens profile file (by number or file name). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand lens; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand info" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand info" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and not __fish_seen_subcommand_from list describe install run check fake help" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and not __fish_seen_subcommand_from list describe install run check fake help" -f -a "list" -d 'Tools that can run here, and the ones Siftshot can install'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and not __fish_seen_subcommand_from list describe install run check fake help" -f -a "describe" -d 'What a tool takes, its parameters and presets, and what hardware it can use here'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and not __fish_seen_subcommand_from list describe install run check fake help" -f -a "install" -d 'Install (or update) a known tool through the uv component, then download its models'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and not __fish_seen_subcommand_from list describe install run check fake help" -f -a "run" -d 'Run a tool over photos; outputs are new files next to them, recorded against their originals'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and not __fish_seen_subcommand_from list describe install run check fake help" -f -a "check" -d 'The tool contract\'s conformance check: describe, a preview, a run, a cancel'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and not __fish_seen_subcommand_from list describe install run check fake help" -f -a "fake" -d 'Siftshot\'s own test tool (follows the contract; for tests)'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and not __fish_seen_subcommand_from list describe install run check fake help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from list" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from describe" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from describe" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from install" -l from -d 'Install from this local checkout or git URL instead of the pinned revision' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from install" -l no-prepare -d 'Don\'t download the tool\'s models now (the first run will)'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from install" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from install" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from run" -l params -d 'Parameters as a JSON object file' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from run" -l set -d 'One parameter: --set lift=80 (repeatable; over --params and --preset)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from run" -l preset -d 'Start from one of the tool\'s presets' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from run" -l out -d 'Write outputs into this folder instead of next to the inputs' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from run" -l preview -d 'A small output in a temporary folder, for a before/after look'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from run" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from run" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from check" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from check" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from fake" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from help" -f -a "list" -d 'Tools that can run here, and the ones Siftshot can install'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from help" -f -a "describe" -d 'What a tool takes, its parameters and presets, and what hardware it can use here'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from help" -f -a "install" -d 'Install (or update) a known tool through the uv component, then download its models'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from help" -f -a "run" -d 'Run a tool over photos; outputs are new files next to them, recorded against their originals'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from help" -f -a "check" -d 'The tool contract\'s conformance check: describe, a preview, a run, a cancel'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from help" -f -a "fake" -d 'Siftshot\'s own test tool (follows the contract; for tests)'
complete -c siftshot -n "__fish_siftshot_using_subcommand tools; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and not __fish_seen_subcommand_from nexxara help" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and not __fish_seen_subcommand_from nexxara help" -f -a "nexxara" -d 'Nexxara: event galleries (https://nexxara.media unless --server or Settings say otherwise)'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and not __fish_seen_subcommand_from nexxara help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and __fish_seen_subcommand_from nexxara" -l server -d 'Nexxara\'s address (default: Settings, else production)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and __fish_seen_subcommand_from nexxara" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and __fish_seen_subcommand_from nexxara" -f -a "signin" -d 'Sign in: shows a code to approve on Nexxara (opens it in the browser); the token goes in the keychain'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and __fish_seen_subcommand_from nexxara" -f -a "signout" -d 'Forget the sign-in on this computer (revoke it in your Nexxara profile\'s Connected apps)'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and __fish_seen_subcommand_from nexxara" -f -a "status" -d 'Who you\'re signed in as'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and __fish_seen_subcommand_from nexxara" -f -a "destinations" -d 'The galleries (company › event › edition) you can upload to, and the companies you can create galleries in'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and __fish_seen_subcommand_from nexxara" -f -a "create-edition" -d 'Create a gallery (and its event, if the company has none by that name) to upload to. Asking again with the same company, event and gallery names gives back the same gallery'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and __fish_seen_subcommand_from nexxara" -f -a "edition-watermark" -d 'Set a gallery\'s own watermark, drawn by Nexxara on what it serves (PNG, JPEG, WebP; an SVG is drawn as a PNG first)'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and __fish_seen_subcommand_from nexxara" -f -a "upload" -d 'Upload photos (or the picks under a folder) to a gallery, with the metadata you allow. Resumable. With --replace, photos already in the gallery (by Siftshot\'s record of what it sent, else by file name) whose file changed (a new edit) take over their gallery photo instead of arriving as new ones; unchanged ones are skipped'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and __fish_seen_subcommand_from nexxara" -f -a "match" -d 'Match local photos to the photos already in a gallery (Siftshot\'s record of what it sent, else the file name: DSC01019.ARW went as DSC01019.jpg) and remember the matches, so `upload --replace` knows which gallery photo each one is. Says, per photo, whether it changed since (replace) or not (skip)'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and __fish_seen_subcommand_from nexxara" -f -a "jobs" -d 'Uploads that didn\'t finish (to --resume)'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and __fish_seen_subcommand_from nexxara" -f -a "live" -d 'Publish while tethering: receive shots as `tether` does and send each frame you pick (in Siftshot or with `mark --flag pick`) to a gallery. A frame not picked never goes, and nothing sent is taken back. Uses the job, retries and resume of `upload`: what\'s left when you stop resumes with `upload --resume`'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and __fish_seen_subcommand_from nexxara" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and __fish_seen_subcommand_from help" -f -a "nexxara" -d 'Nexxara: event galleries (https://nexxara.media unless --server or Settings say otherwise)'
complete -c siftshot -n "__fish_siftshot_using_subcommand publish; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and not __fish_seen_subcommand_from status lookup find list tag help" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and not __fish_seen_subcommand_from status lookup find list tag help" -f -a "status" -d 'Whether place names are installed, which version and how many places'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and not __fish_seen_subcommand_from status lookup find list tag help" -f -a "lookup" -d 'The place nearest a latitude and longitude (decimal degrees; south and west negative)'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and not __fish_seen_subcommand_from status lookup find list tag help" -f -a "find" -d 'A place by name ("Lisbon", "São Paulo"): the most populous of that name'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and not __fish_seen_subcommand_from status lookup find list tag help" -f -a "list" -d 'Shots with a location and the place nearest each (from the library\'s catalog)'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and not __fish_seen_subcommand_from status lookup find list tag help" -f -a "tag" -d 'Write each photo\'s place (City, State, Country, Country Code) into the library and its Lightroom sidecar, from its GPS. A place you, Lightroom or another app set is never replaced'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and not __fish_seen_subcommand_from status lookup find list tag help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from status" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from status" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from lookup" -l km -d 'Only places this close, km' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from lookup" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from lookup" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from find" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from find" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from list" -l library -d 'The library (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from list" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from tag" -s n -l dry-run -d 'Say what would be tagged; write nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from tag" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from tag" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from help" -f -a "status" -d 'Whether place names are installed, which version and how many places'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from help" -f -a "lookup" -d 'The place nearest a latitude and longitude (decimal degrees; south and west negative)'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from help" -f -a "find" -d 'A place by name ("Lisbon", "São Paulo"): the most populous of that name'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from help" -f -a "list" -d 'Shots with a location and the place nearest each (from the library\'s catalog)'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from help" -f -a "tag" -d 'Write each photo\'s place (City, State, Country, Country Code) into the library and its Lightroom sidecar, from its GPS. A place you, Lightroom or another app set is never replaced'
complete -c siftshot -n "__fish_siftshot_using_subcommand places; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and not __fish_seen_subcommand_from setup index list name merge forget help" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and not __fish_seen_subcommand_from setup index list name merge forget help" -f -a "setup" -d 'Switch People on (answering whether you use siftshot for paid or commercial work: "no" uses ArcFace, whose licence is non-commercial research use; "yes" uses SFace) or off'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and not __fish_seen_subcommand_from setup index list name merge forget help" -f -a "index" -d 'Find and group the faces in photos not looked at yet (the app does this in the background)'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and not __fish_seen_subcommand_from setup index list name merge forget help" -f -a "list" -d 'List the people found, most photographed first'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and not __fish_seen_subcommand_from setup index list name merge forget help" -f -a "name" -d 'Name a person (by number from `list`, or their current name); an empty name clears it'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and not __fish_seen_subcommand_from setup index list name merge forget help" -f -a "merge" -d 'Merge people who are the same person into the first one named'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and not __fish_seen_subcommand_from setup index list name merge forget help" -f -a "forget" -d 'Forget one person (their name, grouping and faces), or with --all every face, vector, crop and name of the library'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and not __fish_seen_subcommand_from setup index list name merge forget help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from setup" -l commercial -d 'Do you use siftshot for paid or commercial work?' -r -f -a "yes\t''
no\t''"
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from setup" -s y -l yes -d 'Accept ArcFace\'s licence terms without asking (they\'re printed either way)'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from setup" -s n -l dry-run -d 'Show what would change; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from setup" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from setup" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from index" -l limit -d 'At most this many photos this run' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from index" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from index" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from list" -l all -d 'Also list hidden people'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from list" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from name" -l library -d 'The photo library (default: the saved one)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from name" -s n -l dry-run -d 'Show what would change; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from name" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from name" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from merge" -l library -d 'The photo library (default: the saved one)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from merge" -s n -l dry-run -d 'Show what would change; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from merge" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from merge" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from forget" -l library -d 'The photo library (default: the saved one)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from forget" -l all -d 'Every face, vector, crop and name of the library (and People off)'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from forget" -s y -l yes -d 'Don\'t ask "are you sure?"'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from forget" -s n -l dry-run -d 'Show what would be forgotten; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from forget" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from forget" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from help" -f -a "setup" -d 'Switch People on (answering whether you use siftshot for paid or commercial work: "no" uses ArcFace, whose licence is non-commercial research use; "yes" uses SFace) or off'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from help" -f -a "index" -d 'Find and group the faces in photos not looked at yet (the app does this in the background)'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from help" -f -a "list" -d 'List the people found, most photographed first'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from help" -f -a "name" -d 'Name a person (by number from `list`, or their current name); an empty name clears it'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from help" -f -a "merge" -d 'Merge people who are the same person into the first one named'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from help" -f -a "forget" -d 'Forget one person (their name, grouping and faces), or with --all every face, vector, crop and name of the library'
complete -c siftshot -n "__fish_siftshot_using_subcommand people; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand xmp" -l ai-tags -d 'Also write AI tags as keywords under "siftshot" (default: the saved setting)'
complete -c siftshot -n "__fish_siftshot_using_subcommand xmp" -s n -l dry-run -d 'List exactly which sidecars would be created or changed; write nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand xmp" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand xmp" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand lightroom; and not __fish_seen_subcommand_from import help" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand lightroom; and not __fish_seen_subcommand_from import help" -f -a "import" -d 'Read a Lightroom Classic catalog (.lrcat) and give its photos\' marks, keywords, captions and collections to the same photos in a Siftshot library. Photos are found where they are (or by their folders under the library); none is moved or copied. A mark changed in Siftshot after Lightroom\'s last change to that photo is kept, and said so. The catalog is opened read-only; while Lightroom has it open, a copy is read'
complete -c siftshot -n "__fish_siftshot_using_subcommand lightroom; and not __fish_seen_subcommand_from import help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand lightroom; and __fish_seen_subcommand_from import" -l into -d 'The library the photos are in (default: the photo library in Settings)' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand lightroom; and __fish_seen_subcommand_from import" -s n -l dry-run -d 'Report what would change; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand lightroom; and __fish_seen_subcommand_from import" -s y -l yes -d 'Don\'t ask "are you sure?"'
complete -c siftshot -n "__fish_siftshot_using_subcommand lightroom; and __fish_seen_subcommand_from import" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand lightroom; and __fish_seen_subcommand_from import" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand lightroom; and __fish_seen_subcommand_from help" -f -a "import" -d 'Read a Lightroom Classic catalog (.lrcat) and give its photos\' marks, keywords, captions and collections to the same photos in a Siftshot library. Photos are found where they are (or by their folders under the library); none is moved or copied. A mark changed in Siftshot after Lightroom\'s last change to that photo is kept, and said so. The catalog is opened read-only; while Lightroom has it open, a copy is read'
complete -c siftshot -n "__fish_siftshot_using_subcommand lightroom; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand edit" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand edit" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand look" -l size -d 'Long edge of each preview, px' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand look" -l out -d 'Write the previews here instead of a new temporary folder' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand look" -l picks -d 'Only your picks'
complete -c siftshot -n "__fish_siftshot_using_subcommand look" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand look" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand suggest-edit" -l params -d 'The look as JSON: only the fields you change, in the develop sliders\' units, e.g. \'{"exposure":1.1,"blacks":-40,"rolloff":60,"purple_sat":-25,"skin_lum":12,"mask":{"ellipses":[{"cx":0.55,"cy":0.47,"rx":0.26,"ry":0.32}],"ev":1.4},"pop":35}\'' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand suggest-edit" -l style -d 'The look --auto makes: natural (corrects, the colour tamed) or club (lean into the darkness, the people lifted and popped, colour as shot: premium club photos)' -r -f -a "natural\t''
club\t''"
complete -c siftshot -n "__fish_siftshot_using_subcommand suggest-edit" -l reason -d 'Why, in a few words (shown to the owner). --auto gives its own when left out' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand suggest-edit" -l auto -d 'Compute it from the faces (or marked subjects) and the frame\'s stats; --params then refines it'
complete -c siftshot -n "__fish_siftshot_using_subcommand suggest-edit" -s n -l dry-run -d 'Show the look that would be stored; store nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand suggest-edit" -s y -l yes -d 'Don\'t ask'
complete -c siftshot -n "__fish_siftshot_using_subcommand suggest-edit" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand suggest-edit" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand render" -l out -d 'The JPEG to write' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand render" -l size -d 'Long edge, px' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand render" -l suggested -d 'With the photo\'s suggested edit applied'
complete -c siftshot -n "__fish_siftshot_using_subcommand render" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand render" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand suggestions" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand suggestions" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand apply-suggestion" -l day -d 'Every suggestion in this day folder' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand apply-suggestion" -s n -l dry-run -d 'Say what would change; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand apply-suggestion" -s y -l yes -d 'Don\'t ask'
complete -c siftshot -n "__fish_siftshot_using_subcommand apply-suggestion" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand apply-suggestion" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand dismiss-suggestion" -l day -d 'Every suggestion in this day folder' -r -F
complete -c siftshot -n "__fish_siftshot_using_subcommand dismiss-suggestion" -s n -l dry-run -d 'Say what would be forgotten; forget nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand dismiss-suggestion" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand dismiss-suggestion" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand subjects" -l set -d 'The subjects as JSON, \'[{"x":0.4,"y":0.5,"r":0.1}]\' (\'[]\' clears)' -r
complete -c siftshot -n "__fish_siftshot_using_subcommand subjects" -s n -l dry-run -d 'Show what would be set; change nothing'
complete -c siftshot -n "__fish_siftshot_using_subcommand subjects" -s y -l yes -d 'Don\'t ask'
complete -c siftshot -n "__fish_siftshot_using_subcommand subjects" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand subjects" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand editors" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand editors" -s h -l help -d 'Print help'
complete -c siftshot -n "__fish_siftshot_using_subcommand open-in" -l json -d 'Print the result as JSON (docs/cli/json.md); messages go to stderr'
complete -c siftshot -n "__fish_siftshot_using_subcommand open-in" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "import" -d 'Import a card (auto-detected if SOURCE is omitted) or any folder. --photos/--videos and the RAW/JPEG/sidecar switches apply to this run only; --save remembers them as the app\'s settings'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "organize" -d 'Move an existing folder (e.g. an old DCIM dump) into the dated library layout. Duplicates already in the library are left where they are and reported'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "merge" -d 'Merge old camera dumps (100MSDCF, DCIM…) into the library, exports beside it, keeping a Lightroom Classic catalog pointing at everything that moves'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "cull" -d 'Find stacks (bursts, brackets), blurry frames, misfires, closed eyes and soft faces in a folder; suggest picks (suggestions only: your own flags, stars and labels are listed beside them)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "coverage" -d 'Who must appear in a shoot and who has no sharp, eyes-open keeper yet (People\'s names, the cull\'s eyes and focus, your picks). DAY is a library day folder; without --names, its saved list'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "stack" -d 'Stack photos by hand (the first, or --top, stands for them); they leave any stack they were in'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "unstack" -d 'Take photos out of their stacks (yours, a burst, a tool\'s); they stay out of automatic stacks'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "clocks" -d 'Camera clocks: line up a second body from one moment both saw, so bursts and culling work across cameras'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "profile" -d 'Your culling profile (the taste model suggestions follow): show it, reset it, save it to a file or use one from another computer or a second shooter. One file, no account'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "dust" -d 'Find sensor dust: per camera body, specks that stay put across a day\'s photos (smooth areas only). DIR is a day folder or a library (every day in it). Results are cached in the library\'s .siftshot'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "picks" -d 'Trace exports back to their originals (your picks), report per shoot / per day, and save the export record the taste model learns from'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "search" -d 'Search the library as the app\'s search box does: "sharp picks of Anna at the beach, 85mm, 2025" is read into filters (people, flags, stars, labels, dates, camera, focal length, sharp) and words, found in names, keywords, captions, places and text in the picture, then by what the pictures look like (the AI, when installed)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "similar" -d 'Shots that look like a photo, or with --duplicates near-duplicates across the library (alike and taken close together), each group with the one to keep'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "collections" -d 'Collections: saved queries over flags, stars, labels, dates, camera, lens, text, people, and hand-picked lists (Lightroom\'s collections arrive as those)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "duplicates" -d 'The same photo in several places: exact copies (by content) across the library, every other catalogued library that\'s plugged in, and the folders or cards given; with --near, also look-alikes taken close together in the library (needs the AI index). Shows only: nothing is ever deleted'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "stats" -d 'What the library was shot with and what was kept: cameras, lenses and focal lengths by photo count, each with its keep rate (picks among flagged photos). From the catalog; reads no photo'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "catalog" -d 'Refresh the library\'s catalog (kept off the drive, for browsing it unplugged), or with --offline list the libraries that aren\'t plugged in'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "reattach" -d 'Find photos moved or renamed outside Siftshot (Finder, Explorer) and carry their edits, marks, faces and the rest to where they are now. Exact matches by content only; the app and `catalog` do this by themselves'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "keywords" -d 'Keywords (hierarchical: "Places|Sydney") and IPTC fields of photos, written to their Lightroom sidecars'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "mark" -d 'Set your own marks on photos (what P/X, 0–5 and the colour keys do in the app): a flag, stars, a colour label. The cull\'s suggestions are never marks; this is how a script acts on them'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "completions" -d 'Print a shell completion script (bash, zsh, fish, powershell) to stdout, e.g. `siftshot completions zsh > ~/.zfunc/_siftshot`'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "index" -d 'Local AI: embed the library (SigLIP 2), learn your taste from your exports and flags, tag photos'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "exports-reorg" -d 'File exports as {year}/{date} {Shoot}/… (dates from the photos) and optionally name library days after the shoots exported from them. Lightroom is kept in sync'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "watch" -d 'Wait for a camera card in the terminal and offer to import it (what the tray does)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "tether" -d 'Receive shots as you take them and file them like a card import, from the source chosen in Settings (or --source): the camera\'s FTP transfer (Wi-Fi, LAN, USB-LAN), a camera plugged in over USB (Windows, macOS), or a phone running Shutterdrop (pair it with `siftshot phone pair`)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "phone" -d 'Phones as a tether source (Shutterdrop on iOS or Android): pairing and the paired phones'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "segment" -d 'A day\'s segments: numbered sub-folders ("01 Ceremony", "02") started while tethered, named now or later'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "export" -d 'Export photos (or the picks under a folder) to JPEGs in a folder, as the Export sheet does: each with its edit, at a size, with your watermarks that are on (unless --no-watermark). Never changes the photos or their edits'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "watermark" -d 'Your watermarks: set once (PNG, JPEG or SVG logos, or a line of text, each in its corner), laid by Export and Publish while on'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "config" -d 'Show the saved settings and where they live (passwords and keys left out)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "sync" -d 'Main library ⇄ travel machine over the home network (see `siftshot sync --help`)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "components" -d 'Check for (and with --install, fetch) the latest ffmpeg, AI runtime (CUDA on NVIDIA), AI model, lens profiles, face and People models and uv. Without --install nothing changes'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "lens" -d 'Your lens profiles: Adobe .lcp files from a lens maker, for lenses the lens database doesn\'t know. A matching one corrects before the file\'s own data and the lens database'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "info" -d 'Show what siftshot reads from files: kind, shot time and where it came from, the lens and its correction; for a folder, the lenses its photos were shot with'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "tools" -d 'External tools that follow Siftshot\'s tool contract (clean-backdrop, …): list, describe, install, run, check'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "publish" -d 'Publish photos to a website: Nexxara galleries (sign in, list galleries, upload picks with their metadata)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "places" -d 'Where photos were taken: place names from GPS, offline (GeoNames), and tagging photos with them'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "people" -d 'People: faces recognised and grouped into persons, all on this computer (see `siftshot people --help`)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "xmp" -d 'Write your flags and edits into the XMP sidecars Lightroom Classic reads (a library or a folder in one)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "lightroom" -d 'Lightroom Classic: bring a catalog\'s folders, collections, flags, stars, labels, keywords and captions into a Siftshot library (the catalog is only read, never changed)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "edit" -d 'The develop settings a photo starts from: Siftshot\'s edit, else Lightroom\'s basic tone, white balance and crop read back from its sidecar (saved as Siftshot\'s only once you edit). Reads only'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "look" -d 'Editing as an agent: small previews of photos as they look now (their edit, cropped) in a temporary folder, with each frame\'s crop, subjects (the owner\'s marks, else detected faces, mapped into the cropped frame), exposure stats and any suggestion. Reads only'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "suggest-edit" -d 'Store a suggested edit for a photo: the colour and subject half (exposure, white balance, blacks, highlight roll-off, purple/skin, vibrance, the subject mask, pop and sheen), never its crop. The owner applies or dismisses it in the library'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "render" -d 'Render a photo with its edit (or, with --suggested, its suggestion applied) to a JPEG, to check it'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "suggestions" -d 'The suggested edits in a day folder (stale ones said: the crop changed since). Reads only'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "apply-suggestion" -d 'Apply suggested edits: each merged into its photo\'s edit (the owner\'s crop kept), as one change'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "dismiss-suggestion" -d 'Forget suggested edits'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "subjects" -d 'The subjects marked by hand on a photo (in its cropped frame), or set them with --set. They win over detected faces for look and suggest-edit --auto'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "editors" -d 'The photo editors Siftshot can hand photos to (Lightroom Classic, LightCraft) and where they are installed'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "open-in" -d 'Open photos in Lightroom Classic or LightCraft, when installed'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and not __fish_seen_subcommand_from import organize merge cull coverage stack unstack clocks profile dust picks search similar collections duplicates stats catalog reattach keywords mark completions index exports-reorg watch tether phone segment export watermark config sync components lens info tools publish places people xmp lightroom edit look suggest-edit render suggestions apply-suggestion dismiss-suggestion subjects editors open-in help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from clocks" -f -a "list" -d 'List each body\'s offset'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from clocks" -f -a "match" -d 'REFERENCE and OTHER show the same moment from two bodies: OTHER\'s body clock is moved to match'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from clocks" -f -a "reset" -d 'Forget every offset (each camera\'s times as it wrote them). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from profile" -f -a "show" -d 'Show the profile: its file, what it learned from, whether it\'s learning'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from profile" -f -a "reset" -d 'Forget what it learned: it learns again only from picks made from now on. Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from profile" -f -a "export" -d 'Save the profile to FILE'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from profile" -f -a "import" -d 'Use the profile in FILE instead of this library\'s (it stays as it is until learning is switched on). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from profile" -f -a "learn" -d 'Learn from this library\'s picks (on) or keep the profile as it is (off)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from collections" -f -a "list" -d 'List saved collections'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from collections" -f -a "add" -d 'Save a collection (replaces one of the same name)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from collections" -f -a "show" -d 'The shots in a collection (by name or id), or in an unsaved query'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from collections" -f -a "remove" -d 'Delete a collection (by name or id)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from phone" -f -a "status" -d 'The paired phones (name, when each last sent a shot), the port, and whether a code is shown'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from phone" -f -a "pair" -d 'Show a pairing code for Shutterdrop (6 digits, once, for 5 minutes); the receiver that\'s running (Siftshot with Phone chosen, or `siftshot tether --source phone`) accepts it'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from phone" -f -a "forget" -d 'Forget a paired phone (by name or id), or every one with --all: its shots are refused until it pairs again. Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from segment" -f -a "list" -d 'List a day\'s segments'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from segment" -f -a "rename" -d 'Name (or rename) segment NUMBER of a day: "02" → "02 Portraits - Botanic Garden". Lightroom is kept in sync'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from watermark" -f -a "list" -d 'Your watermarks (numbered), whether each is on, and where Siftshot keeps its copies'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from watermark" -f -a "add" -d 'Add a watermark: a PNG (its transparency kept), JPEG or SVG (drawn sharp at each export\'s size), copied into Siftshot\'s data folder so deleting the original doesn\'t lose it; or --text. It\'s on (laid on every export and publish) unless --off'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from watermark" -f -a "set" -d 'Switch a watermark (by name or number) on or off, or change how it looks'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from watermark" -f -a "remove" -d 'Remove a watermark (by name or number). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from watermark" -f -a "clear" -d 'Remove every watermark (exports and publishing go without). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from sync" -f -a "status" -d 'Show this computer\'s role, its main library / travel machines, and main libraries on the network'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from sync" -f -a "role" -d 'Make this computer the main library (others send to it) or a travel machine, or neither'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from sync" -f -a "serve" -d 'Main library: serve travel machines (and show a pairing code) until Ctrl+C'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from sync" -f -a "pair" -d 'Travel machine: pair with a main library using the code it shows'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from sync" -f -a "push" -d 'Travel machine: send everything new to the main library, then (if you say so) free the space'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from lens" -f -a "add-profile" -d 'Add a lens profile (an Adobe .lcp, as lens makers ship them), copied into Siftshot\'s data folder. It\'s used for photos taken with that lens: a raw profile when developing from raw, a JPEG one for what the camera rendered'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from lens" -f -a "profiles" -d 'Your lens profiles (numbered), what each covers, and where Siftshot keeps them'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from lens" -f -a "remove-profile" -d 'Remove a lens profile file (by number or file name). Asks first'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from tools" -f -a "list" -d 'Tools that can run here, and the ones Siftshot can install'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from tools" -f -a "describe" -d 'What a tool takes, its parameters and presets, and what hardware it can use here'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from tools" -f -a "install" -d 'Install (or update) a known tool through the uv component, then download its models'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from tools" -f -a "run" -d 'Run a tool over photos; outputs are new files next to them, recorded against their originals'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from tools" -f -a "check" -d 'The tool contract\'s conformance check: describe, a preview, a run, a cancel'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from tools" -f -a "fake" -d 'Siftshot\'s own test tool (follows the contract; for tests)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from publish" -f -a "nexxara" -d 'Nexxara: event galleries (https://nexxara.media unless --server or Settings say otherwise)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from places" -f -a "status" -d 'Whether place names are installed, which version and how many places'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from places" -f -a "lookup" -d 'The place nearest a latitude and longitude (decimal degrees; south and west negative)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from places" -f -a "find" -d 'A place by name ("Lisbon", "São Paulo"): the most populous of that name'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from places" -f -a "list" -d 'Shots with a location and the place nearest each (from the library\'s catalog)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from places" -f -a "tag" -d 'Write each photo\'s place (City, State, Country, Country Code) into the library and its Lightroom sidecar, from its GPS. A place you, Lightroom or another app set is never replaced'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from people" -f -a "setup" -d 'Switch People on (answering whether you use siftshot for paid or commercial work: "no" uses ArcFace, whose licence is non-commercial research use; "yes" uses SFace) or off'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from people" -f -a "index" -d 'Find and group the faces in photos not looked at yet (the app does this in the background)'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from people" -f -a "list" -d 'List the people found, most photographed first'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from people" -f -a "name" -d 'Name a person (by number from `list`, or their current name); an empty name clears it'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from people" -f -a "merge" -d 'Merge people who are the same person into the first one named'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from people" -f -a "forget" -d 'Forget one person (their name, grouping and faces), or with --all every face, vector, crop and name of the library'
complete -c siftshot -n "__fish_siftshot_using_subcommand help; and __fish_seen_subcommand_from lightroom" -f -a "import" -d 'Read a Lightroom Classic catalog (.lrcat) and give its photos\' marks, keywords, captions and collections to the same photos in a Siftshot library. Photos are found where they are (or by their folders under the library); none is moved or copied. A mark changed in Siftshot after Lightroom\'s last change to that photo is kept, and said so. The catalog is opened read-only; while Lightroom has it open, a copy is read'

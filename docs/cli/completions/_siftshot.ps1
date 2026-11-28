
using namespace System.Management.Automation
using namespace System.Management.Automation.Language

Register-ArgumentCompleter -Native -CommandName 'siftshot' -ScriptBlock {
    param($wordToComplete, $commandAst, $cursorPosition)

    $commandElements = $commandAst.CommandElements
    $command = @(
        'siftshot'
        for ($i = 1; $i -lt $commandElements.Count; $i++) {
            $element = $commandElements[$i]
            if ($element -isnot [StringConstantExpressionAst] -or
                $element.StringConstantType -ne [StringConstantType]::BareWord -or
                $element.Value.StartsWith('-') -or
                $element.Value -eq $wordToComplete) {
                break
        }
        $element.Value
    }) -join ';'

    $completions = @(switch ($command) {
        'siftshot' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('-V', '-V ', [CompletionResultType]::ParameterName, 'Print version')
            [CompletionResult]::new('--version', '--version', [CompletionResultType]::ParameterName, 'Print version')
            [CompletionResult]::new('import', 'import', [CompletionResultType]::ParameterValue, 'Import a card (auto-detected if SOURCE is omitted) or any folder')
            [CompletionResult]::new('organize', 'organize', [CompletionResultType]::ParameterValue, 'Move an existing folder (e.g. an old DCIM dump) into the dated library layout. Duplicates already in the library are left where they are and reported')
            [CompletionResult]::new('merge', 'merge', [CompletionResultType]::ParameterValue, 'Merge old camera dumps (100MSDCF, DCIM…) into the library, exports beside it, keeping a Lightroom Classic catalog pointing at everything that moves')
            [CompletionResult]::new('cull', 'cull', [CompletionResultType]::ParameterValue, 'Find stacks (bursts, brackets), blurry frames, misfires, closed eyes and soft faces in a folder; suggest picks')
            [CompletionResult]::new('coverage', 'coverage', [CompletionResultType]::ParameterValue, 'Who must appear in a shoot and who has no sharp, eyes-open keeper yet (People''s names, the cull''s eyes and focus, your picks). DAY is a library day folder; without --names, its saved list')
            [CompletionResult]::new('stack', 'stack', [CompletionResultType]::ParameterValue, 'Stack photos by hand (the first, or --top, stands for them); they leave any stack they were in')
            [CompletionResult]::new('unstack', 'unstack', [CompletionResultType]::ParameterValue, 'Take photos out of their stacks (yours, a burst, a tool''s); they stay out of automatic stacks')
            [CompletionResult]::new('clocks', 'clocks', [CompletionResultType]::ParameterValue, 'Camera clocks: line up a second body from one moment both saw, so bursts and culling work across cameras. `clocks LIBRARY` lists the offsets')
            [CompletionResult]::new('profile', 'profile', [CompletionResultType]::ParameterValue, 'Your culling profile (the taste model suggestions follow): show it, reset it, save it to a file or use one from another computer or a second shooter. One file, no account')
            [CompletionResult]::new('dust', 'dust', [CompletionResultType]::ParameterValue, 'Find sensor dust: per camera body, specks that stay put across a day''s photos (smooth areas only). DIR is a day folder or a library (every day in it). Results are cached in the library''s .siftshot')
            [CompletionResult]::new('picks', 'picks', [CompletionResultType]::ParameterValue, 'Trace exports back to their originals (your picks) and report per shoot / per day')
            [CompletionResult]::new('search', 'search', [CompletionResultType]::ParameterValue, 'Search the library as the app''s search box does: "sharp picks of Anna at the beach, 85mm, 2025" is read into filters (people, flags, stars, labels, dates, camera, focal length, sharp) and words, found in names, keywords, captions, places and text in the picture, then by what the pictures look like (the AI, when installed)')
            [CompletionResult]::new('similar', 'similar', [CompletionResultType]::ParameterValue, 'Shots that look like a photo, or with --duplicates near-duplicates across the library (alike and taken close together), each group with the one to keep')
            [CompletionResult]::new('collections', 'collections', [CompletionResultType]::ParameterValue, 'Smart collections: saved queries over flags, stars, labels, dates, camera, lens, text, people')
            [CompletionResult]::new('duplicates', 'duplicates', [CompletionResultType]::ParameterValue, 'The same photo in several places: exact copies (by content) across the library, every other catalogued library that''s plugged in, and the folders or cards given; with --near, also look-alikes taken close together in the library (needs the AI index). Shows only: nothing is ever deleted')
            [CompletionResult]::new('stats', 'stats', [CompletionResultType]::ParameterValue, 'What the library was shot with and what was kept: cameras, lenses and focal lengths by photo count, each with its keep rate (picks among flagged photos). From the catalog; reads no photo')
            [CompletionResult]::new('catalog', 'catalog', [CompletionResultType]::ParameterValue, 'Refresh the library''s catalog (kept off the drive, for browsing it unplugged), or with --offline list the libraries that aren''t plugged in')
            [CompletionResult]::new('reattach', 'reattach', [CompletionResultType]::ParameterValue, 'Find photos moved or renamed outside Siftshot (Finder, Explorer) and carry their edits, marks, faces and the rest to where they are now. Exact matches by content only; the app and `catalog` do this by themselves')
            [CompletionResult]::new('keywords', 'keywords', [CompletionResultType]::ParameterValue, 'Keywords (hierarchical: "Places|Sydney") and IPTC fields of photos, written to their Lightroom sidecars')
            [CompletionResult]::new('index', 'index', [CompletionResultType]::ParameterValue, 'Local AI: embed the library (SigLIP 2), learn your taste from your exports and flags, tag photos')
            [CompletionResult]::new('exports-reorg', 'exports-reorg', [CompletionResultType]::ParameterValue, 'File exports as {year}/{date} {Shoot}/… (dates from the photos) and optionally name library days after the shoots exported from them. Lightroom is kept in sync')
            [CompletionResult]::new('watch', 'watch', [CompletionResultType]::ParameterValue, 'Wait for a camera card in the terminal and offer to import it (what the tray does)')
            [CompletionResult]::new('tether', 'tether', [CompletionResultType]::ParameterValue, 'Receive shots from the camera as you take them and file them like a card import: its FTP transfer (Wi-Fi, LAN, USB-LAN), and any camera plugged in over USB (Windows, macOS)')
            [CompletionResult]::new('segment', 'segment', [CompletionResultType]::ParameterValue, 'A day''s segments: numbered sub-folders ("01 Ceremony", "02") started while tethered, named now or later')
            [CompletionResult]::new('config', 'config', [CompletionResultType]::ParameterValue, 'Show the saved presets and where they live')
            [CompletionResult]::new('sync', 'sync', [CompletionResultType]::ParameterValue, 'Main library ⇄ travel machine over the home network (see `siftshot sync --help`)')
            [CompletionResult]::new('components', 'components', [CompletionResultType]::ParameterValue, 'Check for (and with --install, fetch) the latest ffmpeg, AI runtime (CUDA on NVIDIA) and AI model')
            [CompletionResult]::new('info', 'info', [CompletionResultType]::ParameterValue, 'Show what siftshot reads from files: kind, shot time and where it came from, the lens and its correction; for a folder, the lenses its photos were shot with')
            [CompletionResult]::new('tools', 'tools', [CompletionResultType]::ParameterValue, 'External tools that follow Siftshot''s tool contract (clean-backdrop, …): list, describe, install, run, check')
            [CompletionResult]::new('publish', 'publish', [CompletionResultType]::ParameterValue, 'Publish photos to a website: Nexxara galleries (sign in, list galleries, upload picks with their metadata)')
            [CompletionResult]::new('places', 'places', [CompletionResultType]::ParameterValue, 'Where photos were taken: place names from GPS, offline (GeoNames), and tagging photos with them')
            [CompletionResult]::new('people', 'people', [CompletionResultType]::ParameterValue, 'People: faces recognised and grouped into persons, all on this computer (see `siftshot people --help`)')
            [CompletionResult]::new('xmp', 'xmp', [CompletionResultType]::ParameterValue, 'Write your flags and edits into the XMP sidecars Lightroom Classic reads (a library or a folder in one)')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;import' {
            [CompletionResult]::new('--photos', '--photos', [CompletionResultType]::ParameterName, 'Photo library folder')
            [CompletionResult]::new('--videos', '--videos', [CompletionResultType]::ParameterName, 'Video library folder')
            [CompletionResult]::new('--video-event', '--video-event', [CompletionResultType]::ParameterName, 'Name the new video day folders after the event, e.g. "Beach Wedding - Byron Bay" → 2026/2026-11-21 Beach Wedding - Byron Bay. Prefix "YYYY-MM-DD=" to name one day only (repeatable). Photos keep plain dated folders')
            [CompletionResult]::new('--no-photos', '--no-photos', [CompletionResultType]::ParameterName, 'Skip photos this time')
            [CompletionResult]::new('--no-videos', '--no-videos', [CompletionResultType]::ParameterName, 'Skip videos this time')
            [CompletionResult]::new('--raw-only', '--raw-only', [CompletionResultType]::ParameterName, 'RAW only: leave camera JPEGs that have a RAW twin (remembered)')
            [CompletionResult]::new('--jpeg', '--jpeg', [CompletionResultType]::ParameterName, 'Keep camera JPEGs next to RAWs (remembered)')
            [CompletionResult]::new('--no-sidecars', '--no-sidecars', [CompletionResultType]::ParameterName, 'Don''t copy Sony video XML sidecars (remembered)')
            [CompletionResult]::new('-n', '-n', [CompletionResultType]::ParameterName, 'Show what would happen; change nothing')
            [CompletionResult]::new('--dry-run', '--dry-run', [CompletionResultType]::ParameterName, 'Show what would happen; change nothing')
            [CompletionResult]::new('-y', '-y', [CompletionResultType]::ParameterName, 'Don''t ask "are you sure?"')
            [CompletionResult]::new('--yes', '--yes', [CompletionResultType]::ParameterName, 'Don''t ask "are you sure?"')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;organize' {
            [CompletionResult]::new('--photos', '--photos', [CompletionResultType]::ParameterName, 'Photo library folder')
            [CompletionResult]::new('--videos', '--videos', [CompletionResultType]::ParameterName, 'Video library folder')
            [CompletionResult]::new('--video-event', '--video-event', [CompletionResultType]::ParameterName, 'Name the new video day folders after the event, e.g. "Beach Wedding - Byron Bay" → 2026/2026-11-21 Beach Wedding - Byron Bay. Prefix "YYYY-MM-DD=" to name one day only (repeatable). Photos keep plain dated folders')
            [CompletionResult]::new('--recursive', '--recursive', [CompletionResultType]::ParameterName, 'Also take files from subfolders (off by default so curated folders stay put)')
            [CompletionResult]::new('--no-photos', '--no-photos', [CompletionResultType]::ParameterName, 'Skip photos this time')
            [CompletionResult]::new('--no-videos', '--no-videos', [CompletionResultType]::ParameterName, 'Skip videos this time')
            [CompletionResult]::new('--raw-only', '--raw-only', [CompletionResultType]::ParameterName, 'RAW only: leave camera JPEGs that have a RAW twin (remembered)')
            [CompletionResult]::new('--jpeg', '--jpeg', [CompletionResultType]::ParameterName, 'Keep camera JPEGs next to RAWs (remembered)')
            [CompletionResult]::new('--no-sidecars', '--no-sidecars', [CompletionResultType]::ParameterName, 'Don''t copy Sony video XML sidecars (remembered)')
            [CompletionResult]::new('-n', '-n', [CompletionResultType]::ParameterName, 'n')
            [CompletionResult]::new('--dry-run', '--dry-run', [CompletionResultType]::ParameterName, 'dry-run')
            [CompletionResult]::new('-y', '-y', [CompletionResultType]::ParameterName, 'y')
            [CompletionResult]::new('--yes', '--yes', [CompletionResultType]::ParameterName, 'yes')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;merge' {
            [CompletionResult]::new('--scan', '--scan', [CompletionResultType]::ParameterName, 'Search these folders for camera dumps (e.g. --scan D:\Photos --scan F:\Photos)')
            [CompletionResult]::new('--dump', '--dump', [CompletionResultType]::ParameterName, 'Add a specific dump folder')
            [CompletionResult]::new('--named', '--named', [CompletionResultType]::ParameterName, 'Folders of originals that aren''t camera dumps (e.g. phone shots in "Sam"); their day folders keep the folder''s name')
            [CompletionResult]::new('--exports-from', '--exports-from', [CompletionResultType]::ParameterName, 'Folders of exports to move under the exports folder as they are')
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'Library for originals (default: <first --scan>\Library)')
            [CompletionResult]::new('--exports', '--exports', [CompletionResultType]::ParameterName, 'Folder for exports (default: next to the library, \Exports)')
            [CompletionResult]::new('--lightroom', '--lightroom', [CompletionResultType]::ParameterName, 'Lightroom Classic catalog (.lrcat) to keep in sync')
            [CompletionResult]::new('--undo', '--undo', [CompletionResultType]::ParameterName, 'Undo a merge using its log')
            [CompletionResult]::new('--verbose', '--verbose', [CompletionResultType]::ParameterName, 'List every planned move')
            [CompletionResult]::new('-n', '-n', [CompletionResultType]::ParameterName, 'n')
            [CompletionResult]::new('--dry-run', '--dry-run', [CompletionResultType]::ParameterName, 'dry-run')
            [CompletionResult]::new('-y', '-y', [CompletionResultType]::ParameterName, 'y')
            [CompletionResult]::new('--yes', '--yes', [CompletionResultType]::ParameterName, 'yes')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;cull' {
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'Print the full report as JSON')
            [CompletionResult]::new('--no-faces', '--no-faces', [CompletionResultType]::ParameterName, 'Skip the face checks (closed eyes, soft faces)')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;coverage' {
            [CompletionResult]::new('--names', '--names', [CompletionResultType]::ParameterName, 'The names, comma-separated or one per line ("Ann, Ben, Grandma")')
            [CompletionResult]::new('--save', '--save', [CompletionResultType]::ParameterName, 'Keep --names as the day''s list')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;stack' {
            [CompletionResult]::new('--top', '--top', [CompletionResultType]::ParameterName, 'top')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;unstack' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;clocks' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'The library (default: the one the first photo is in, else the configured one)')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('match', 'match', [CompletionResultType]::ParameterValue, 'REFERENCE and OTHER show the same moment from two bodies: OTHER''s body clock is moved to match')
            [CompletionResult]::new('reset', 'reset', [CompletionResultType]::ParameterValue, 'Forget every offset')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;clocks;match' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'The library (default: the one the first photo is in, else the configured one)')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;clocks;reset' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'The library (default: the one the first photo is in, else the configured one)')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;clocks;help' {
            [CompletionResult]::new('match', 'match', [CompletionResultType]::ParameterValue, 'REFERENCE and OTHER show the same moment from two bodies: OTHER''s body clock is moved to match')
            [CompletionResult]::new('reset', 'reset', [CompletionResultType]::ParameterValue, 'Forget every offset')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;clocks;help;match' {
            break
        }
        'siftshot;clocks;help;reset' {
            break
        }
        'siftshot;clocks;help;help' {
            break
        }
        'siftshot;profile' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('reset', 'reset', [CompletionResultType]::ParameterValue, 'Forget what it learned: it learns again only from picks made from now on')
            [CompletionResult]::new('export', 'export', [CompletionResultType]::ParameterValue, 'Save the profile to FILE')
            [CompletionResult]::new('import', 'import', [CompletionResultType]::ParameterValue, 'Use the profile in FILE (it stays as it is until learning is switched on)')
            [CompletionResult]::new('learn', 'learn', [CompletionResultType]::ParameterValue, 'Learn from this library''s picks (on) or keep the profile as it is (off)')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;profile;reset' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;profile;export' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;profile;import' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;profile;learn' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;profile;help' {
            [CompletionResult]::new('reset', 'reset', [CompletionResultType]::ParameterValue, 'Forget what it learned: it learns again only from picks made from now on')
            [CompletionResult]::new('export', 'export', [CompletionResultType]::ParameterValue, 'Save the profile to FILE')
            [CompletionResult]::new('import', 'import', [CompletionResultType]::ParameterValue, 'Use the profile in FILE (it stays as it is until learning is switched on)')
            [CompletionResult]::new('learn', 'learn', [CompletionResultType]::ParameterValue, 'Learn from this library''s picks (on) or keep the profile as it is (off)')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;profile;help;reset' {
            break
        }
        'siftshot;profile;help;export' {
            break
        }
        'siftshot;profile;help;import' {
            break
        }
        'siftshot;profile;help;learn' {
            break
        }
        'siftshot;profile;help;help' {
            break
        }
        'siftshot;dust' {
            [CompletionResult]::new('--state', '--state', [CompletionResultType]::ParameterName, 'Keep the cache in this folder instead of the library''s .siftshot')
            [CompletionResult]::new('--sheet', '--sheet', [CompletionResultType]::ParameterName, 'Write an HTML sheet of every speck before and after removal into DIR (saves nothing)')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'Print the full result (every speck in every photo) as JSON')
            [CompletionResult]::new('--no-save', '--no-save', [CompletionResultType]::ParameterName, 'Write no cache')
            [CompletionResult]::new('--remove', '--remove', [CompletionResultType]::ParameterName, 'Take the dust out: save each photo''s spots in its edit (spots placed by hand stay)')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;picks' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('--exports', '--exports', [CompletionResultType]::ParameterName, 'exports')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'Write the full match list as JSON to this file')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;search' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('-n', '-n', [CompletionResultType]::ParameterName, 'At most this many')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'Print the query as read and the results as JSON (for scripts and agents)')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;similar' {
            [CompletionResult]::new('-n', '-n', [CompletionResultType]::ParameterName, 'n')
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('--window', '--window', [CompletionResultType]::ParameterName, 'Duplicates: compare shots taken at most this many seconds apart')
            [CompletionResult]::new('--min', '--min', [CompletionResultType]::ParameterName, 'Duplicates: how alike (cosine, 0–1)')
            [CompletionResult]::new('--duplicates', '--duplicates', [CompletionResultType]::ParameterName, 'duplicates')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;collections' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('list', 'list', [CompletionResultType]::ParameterValue, 'List saved collections')
            [CompletionResult]::new('add', 'add', [CompletionResultType]::ParameterValue, 'Save a collection (replaces one of the same name)')
            [CompletionResult]::new('show', 'show', [CompletionResultType]::ParameterValue, 'The shots in a collection (by name or id), or in an unsaved query')
            [CompletionResult]::new('remove', 'remove', [CompletionResultType]::ParameterValue, 'Delete a collection (by name or id)')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;collections;list' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;collections;add' {
            [CompletionResult]::new('--flag', '--flag', [CompletionResultType]::ParameterName, 'pick, reject or none (repeat for any of them)')
            [CompletionResult]::new('--stars', '--stars', [CompletionResultType]::ParameterName, 'At least this many stars')
            [CompletionResult]::new('--label', '--label', [CompletionResultType]::ParameterName, 'Red, Yellow, Green, Blue, Purple or none')
            [CompletionResult]::new('--from', '--from', [CompletionResultType]::ParameterName, 'Shot on or after (YYYY-MM-DD)')
            [CompletionResult]::new('--to', '--to', [CompletionResultType]::ParameterName, 'Shot on or before (YYYY-MM-DD)')
            [CompletionResult]::new('--camera', '--camera', [CompletionResultType]::ParameterName, 'camera')
            [CompletionResult]::new('--lens', '--lens', [CompletionResultType]::ParameterName, 'lens')
            [CompletionResult]::new('--folder', '--folder', [CompletionResultType]::ParameterName, 'Part of the folder name')
            [CompletionResult]::new('--keyword', '--keyword', [CompletionResultType]::ParameterName, 'Keywords, any of them (a parent takes its children: "Places" matches "Places|Sydney")')
            [CompletionResult]::new('--words', '--words', [CompletionResultType]::ParameterName, 'Words to find in day/segment names, file names, keywords, captions, places and text in the picture')
            [CompletionResult]::new('--text', '--text', [CompletionResultType]::ParameterName, 'A phrase the picture should look like ("kids on the beach"; the AI)')
            [CompletionResult]::new('--person', '--person', [CompletionResultType]::ParameterName, 'A person id (face identities)')
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('--sharp', '--sharp', [CompletionResultType]::ParameterName, 'Only photos the cull found sharp')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;collections;show' {
            [CompletionResult]::new('--flag', '--flag', [CompletionResultType]::ParameterName, 'pick, reject or none (repeat for any of them)')
            [CompletionResult]::new('--stars', '--stars', [CompletionResultType]::ParameterName, 'At least this many stars')
            [CompletionResult]::new('--label', '--label', [CompletionResultType]::ParameterName, 'Red, Yellow, Green, Blue, Purple or none')
            [CompletionResult]::new('--from', '--from', [CompletionResultType]::ParameterName, 'Shot on or after (YYYY-MM-DD)')
            [CompletionResult]::new('--to', '--to', [CompletionResultType]::ParameterName, 'Shot on or before (YYYY-MM-DD)')
            [CompletionResult]::new('--camera', '--camera', [CompletionResultType]::ParameterName, 'camera')
            [CompletionResult]::new('--lens', '--lens', [CompletionResultType]::ParameterName, 'lens')
            [CompletionResult]::new('--folder', '--folder', [CompletionResultType]::ParameterName, 'Part of the folder name')
            [CompletionResult]::new('--keyword', '--keyword', [CompletionResultType]::ParameterName, 'Keywords, any of them (a parent takes its children: "Places" matches "Places|Sydney")')
            [CompletionResult]::new('--words', '--words', [CompletionResultType]::ParameterName, 'Words to find in day/segment names, file names, keywords, captions, places and text in the picture')
            [CompletionResult]::new('--text', '--text', [CompletionResultType]::ParameterName, 'A phrase the picture should look like ("kids on the beach"; the AI)')
            [CompletionResult]::new('--person', '--person', [CompletionResultType]::ParameterName, 'A person id (face identities)')
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('--sharp', '--sharp', [CompletionResultType]::ParameterName, 'Only photos the cull found sharp')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;collections;remove' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;collections;help' {
            [CompletionResult]::new('list', 'list', [CompletionResultType]::ParameterValue, 'List saved collections')
            [CompletionResult]::new('add', 'add', [CompletionResultType]::ParameterValue, 'Save a collection (replaces one of the same name)')
            [CompletionResult]::new('show', 'show', [CompletionResultType]::ParameterValue, 'The shots in a collection (by name or id), or in an unsaved query')
            [CompletionResult]::new('remove', 'remove', [CompletionResultType]::ParameterValue, 'Delete a collection (by name or id)')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;collections;help;list' {
            break
        }
        'siftshot;collections;help;add' {
            break
        }
        'siftshot;collections;help;show' {
            break
        }
        'siftshot;collections;help;remove' {
            break
        }
        'siftshot;collections;help;help' {
            break
        }
        'siftshot;duplicates' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('--near', '--near', [CompletionResultType]::ParameterName, 'near')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;stats' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'Print JSON (for scripts and agents)')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;catalog' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('--offline', '--offline', [CompletionResultType]::ParameterName, 'offline')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;reattach' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'The library (default: the saved photo library)')
            [CompletionResult]::new('--dry-run', '--dry-run', [CompletionResultType]::ParameterName, 'Show what would be reattached; change nothing')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;keywords' {
            [CompletionResult]::new('--add', '--add', [CompletionResultType]::ParameterName, 'add')
            [CompletionResult]::new('--remove', '--remove', [CompletionResultType]::ParameterName, 'remove')
            [CompletionResult]::new('--title', '--title', [CompletionResultType]::ParameterName, 'title')
            [CompletionResult]::new('--caption', '--caption', [CompletionResultType]::ParameterName, 'caption')
            [CompletionResult]::new('--headline', '--headline', [CompletionResultType]::ParameterName, 'headline')
            [CompletionResult]::new('--creator', '--creator', [CompletionResultType]::ParameterName, 'creator')
            [CompletionResult]::new('--copyright', '--copyright', [CompletionResultType]::ParameterName, 'copyright')
            [CompletionResult]::new('--location', '--location', [CompletionResultType]::ParameterName, 'Sublocation (IPTC Location)')
            [CompletionResult]::new('--city', '--city', [CompletionResultType]::ParameterName, 'city')
            [CompletionResult]::new('--state', '--state', [CompletionResultType]::ParameterName, 'state')
            [CompletionResult]::new('--country', '--country', [CompletionResultType]::ParameterName, 'country')
            [CompletionResult]::new('--country-code', '--country-code', [CompletionResultType]::ParameterName, 'ISO country code ("AU")')
            [CompletionResult]::new('--clear', '--clear', [CompletionResultType]::ParameterName, 'Remove every keyword first')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;index' {
            [CompletionResult]::new('--exports', '--exports', [CompletionResultType]::ParameterName, 'Exports folder: your exported photos are your picks')
            [CompletionResult]::new('--limit', '--limit', [CompletionResultType]::ParameterName, 'Embed at most this many new shots this run')
            [CompletionResult]::new('--tag', '--tag', [CompletionResultType]::ParameterName, 'Print tags for these files afterwards')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;exports-reorg' {
            [CompletionResult]::new('--exports', '--exports', [CompletionResultType]::ParameterName, 'exports')
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('--lightroom', '--lightroom', [CompletionResultType]::ParameterName, 'lightroom')
            [CompletionResult]::new('--name-days', '--name-days', [CompletionResultType]::ParameterName, 'Also rename unnamed library day folders after their shoot ("2025-06-06 Afro Kiz Festival")')
            [CompletionResult]::new('--verbose', '--verbose', [CompletionResultType]::ParameterName, 'verbose')
            [CompletionResult]::new('-n', '-n', [CompletionResultType]::ParameterName, 'n')
            [CompletionResult]::new('--dry-run', '--dry-run', [CompletionResultType]::ParameterName, 'dry-run')
            [CompletionResult]::new('-y', '-y', [CompletionResultType]::ParameterName, 'y')
            [CompletionResult]::new('--yes', '--yes', [CompletionResultType]::ParameterName, 'yes')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;watch' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;tether' {
            [CompletionResult]::new('--port', '--port', [CompletionResultType]::ParameterName, 'Port for the camera to connect to (saved; default 2121)')
            [CompletionResult]::new('--no-usb', '--no-usb', [CompletionResultType]::ParameterName, 'FTP only this time: leave cameras on USB alone (`"usb": false` under `tether` in the settings does it for good)')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help (see more with ''--help'')')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help (see more with ''--help'')')
            break
        }
        'siftshot;segment' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('list', 'list', [CompletionResultType]::ParameterValue, 'List a day''s segments')
            [CompletionResult]::new('rename', 'rename', [CompletionResultType]::ParameterValue, 'Name (or rename) segment NUMBER of a day: "02" → "02 Portraits - Botanic Garden". Lightroom is kept in sync')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;segment;list' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;segment;rename' {
            [CompletionResult]::new('--name', '--name', [CompletionResultType]::ParameterName, 'name')
            [CompletionResult]::new('--place', '--place', [CompletionResultType]::ParameterName, 'place')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;segment;help' {
            [CompletionResult]::new('list', 'list', [CompletionResultType]::ParameterValue, 'List a day''s segments')
            [CompletionResult]::new('rename', 'rename', [CompletionResultType]::ParameterValue, 'Name (or rename) segment NUMBER of a day: "02" → "02 Portraits - Botanic Garden". Lightroom is kept in sync')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;segment;help;list' {
            break
        }
        'siftshot;segment;help;rename' {
            break
        }
        'siftshot;segment;help;help' {
            break
        }
        'siftshot;config' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;sync' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('status', 'status', [CompletionResultType]::ParameterValue, 'Show this computer''s role, its main library / travel machines, and main libraries on the network')
            [CompletionResult]::new('role', 'role', [CompletionResultType]::ParameterValue, 'Make this computer the main library (others send to it) or a travel machine, or neither')
            [CompletionResult]::new('serve', 'serve', [CompletionResultType]::ParameterValue, 'Main library: serve travel machines (and show a pairing code) until Ctrl+C')
            [CompletionResult]::new('pair', 'pair', [CompletionResultType]::ParameterValue, 'Travel machine: pair with a main library using the code it shows. ADDR is host:port, or blank to find it')
            [CompletionResult]::new('push', 'push', [CompletionResultType]::ParameterValue, 'Travel machine: send everything new to the main library, then (if you say so) free the space')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;sync;status' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;sync;role' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;sync;serve' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;sync;pair' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;sync;push' {
            [CompletionResult]::new('--then', '--then', [CompletionResultType]::ParameterName, 'Free this machine''s copies once verified: "free", "recent" (keep 30 days) or "keep"')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;sync;help' {
            [CompletionResult]::new('status', 'status', [CompletionResultType]::ParameterValue, 'Show this computer''s role, its main library / travel machines, and main libraries on the network')
            [CompletionResult]::new('role', 'role', [CompletionResultType]::ParameterValue, 'Make this computer the main library (others send to it) or a travel machine, or neither')
            [CompletionResult]::new('serve', 'serve', [CompletionResultType]::ParameterValue, 'Main library: serve travel machines (and show a pairing code) until Ctrl+C')
            [CompletionResult]::new('pair', 'pair', [CompletionResultType]::ParameterValue, 'Travel machine: pair with a main library using the code it shows. ADDR is host:port, or blank to find it')
            [CompletionResult]::new('push', 'push', [CompletionResultType]::ParameterValue, 'Travel machine: send everything new to the main library, then (if you say so) free the space')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;sync;help;status' {
            break
        }
        'siftshot;sync;help;role' {
            break
        }
        'siftshot;sync;help;serve' {
            break
        }
        'siftshot;sync;help;pair' {
            break
        }
        'siftshot;sync;help;push' {
            break
        }
        'siftshot;sync;help;help' {
            break
        }
        'siftshot;components' {
            [CompletionResult]::new('--only', '--only', [CompletionResultType]::ParameterName, 'Only this component (e.g. ai-model)')
            [CompletionResult]::new('--install', '--install', [CompletionResultType]::ParameterName, 'install')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;info' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;tools' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('list', 'list', [CompletionResultType]::ParameterValue, 'Tools that can run here, and the ones Siftshot can install')
            [CompletionResult]::new('describe', 'describe', [CompletionResultType]::ParameterValue, 'What a tool takes, its parameters and presets, and what hardware it can use here')
            [CompletionResult]::new('install', 'install', [CompletionResultType]::ParameterValue, 'Install (or update) a known tool through the uv component, then download its models')
            [CompletionResult]::new('run', 'run', [CompletionResultType]::ParameterValue, 'Run a tool over photos; outputs are new files next to them, recorded against their originals')
            [CompletionResult]::new('check', 'check', [CompletionResultType]::ParameterValue, 'The tool contract''s conformance check: describe, a preview, a run, a cancel')
            [CompletionResult]::new('fake', 'fake', [CompletionResultType]::ParameterValue, 'Siftshot''s own test tool (follows the contract; for tests)')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;tools;list' {
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;tools;describe' {
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;tools;install' {
            [CompletionResult]::new('--from', '--from', [CompletionResultType]::ParameterName, 'Install from this local checkout or git URL instead of the pinned revision')
            [CompletionResult]::new('--no-prepare', '--no-prepare', [CompletionResultType]::ParameterName, 'Don''t download the tool''s models now (the first run will)')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;tools;run' {
            [CompletionResult]::new('--params', '--params', [CompletionResultType]::ParameterName, 'Parameters as a JSON object file')
            [CompletionResult]::new('--set', '--set', [CompletionResultType]::ParameterName, 'One parameter: --set lift=80 (repeatable; over --params and --preset)')
            [CompletionResult]::new('--preset', '--preset', [CompletionResultType]::ParameterName, 'Start from one of the tool''s presets')
            [CompletionResult]::new('--out', '--out', [CompletionResultType]::ParameterName, 'Write outputs into this folder instead of next to the inputs')
            [CompletionResult]::new('--preview', '--preview', [CompletionResultType]::ParameterName, 'A small output in a temporary folder, for a before/after look')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'The tool''s JSON lines on stdout')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;tools;check' {
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;tools;fake' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;tools;help' {
            [CompletionResult]::new('list', 'list', [CompletionResultType]::ParameterValue, 'Tools that can run here, and the ones Siftshot can install')
            [CompletionResult]::new('describe', 'describe', [CompletionResultType]::ParameterValue, 'What a tool takes, its parameters and presets, and what hardware it can use here')
            [CompletionResult]::new('install', 'install', [CompletionResultType]::ParameterValue, 'Install (or update) a known tool through the uv component, then download its models')
            [CompletionResult]::new('run', 'run', [CompletionResultType]::ParameterValue, 'Run a tool over photos; outputs are new files next to them, recorded against their originals')
            [CompletionResult]::new('check', 'check', [CompletionResultType]::ParameterValue, 'The tool contract''s conformance check: describe, a preview, a run, a cancel')
            [CompletionResult]::new('fake', 'fake', [CompletionResultType]::ParameterValue, 'Siftshot''s own test tool (follows the contract; for tests)')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;tools;help;list' {
            break
        }
        'siftshot;tools;help;describe' {
            break
        }
        'siftshot;tools;help;install' {
            break
        }
        'siftshot;tools;help;run' {
            break
        }
        'siftshot;tools;help;check' {
            break
        }
        'siftshot;tools;help;fake' {
            break
        }
        'siftshot;tools;help;help' {
            break
        }
        'siftshot;publish' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('nexxara', 'nexxara', [CompletionResultType]::ParameterValue, 'Nexxara: event galleries (https://nexxara.media unless --server or Settings say otherwise)')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;publish;nexxara' {
            [CompletionResult]::new('--server', '--server', [CompletionResultType]::ParameterName, 'Nexxara''s address (default: Settings, else production)')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('signin', 'signin', [CompletionResultType]::ParameterValue, 'Sign in: shows a code to approve on Nexxara (opens it in the browser); the token goes in the keychain')
            [CompletionResult]::new('signout', 'signout', [CompletionResultType]::ParameterValue, 'Forget the sign-in on this computer (revoke it in your Nexxara profile''s Connected apps)')
            [CompletionResult]::new('status', 'status', [CompletionResultType]::ParameterValue, 'Who you''re signed in as')
            [CompletionResult]::new('destinations', 'destinations', [CompletionResultType]::ParameterValue, 'The galleries (company › event › edition) you can upload to')
            [CompletionResult]::new('upload', 'upload', [CompletionResultType]::ParameterValue, 'Upload photos (or the picks under a folder) to a gallery, with the metadata you allow. Resumable')
            [CompletionResult]::new('jobs', 'jobs', [CompletionResultType]::ParameterValue, 'Uploads that didn''t finish (to --resume)')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;publish;nexxara;signin' {
            [CompletionResult]::new('--server', '--server', [CompletionResultType]::ParameterName, 'Nexxara''s address (default: Settings, else production)')
            [CompletionResult]::new('--no-browser', '--no-browser', [CompletionResultType]::ParameterName, 'Only print the address; don''t open a browser')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;publish;nexxara;signout' {
            [CompletionResult]::new('--server', '--server', [CompletionResultType]::ParameterName, 'Nexxara''s address (default: Settings, else production)')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;publish;nexxara;status' {
            [CompletionResult]::new('--server', '--server', [CompletionResultType]::ParameterName, 'Nexxara''s address (default: Settings, else production)')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;publish;nexxara;destinations' {
            [CompletionResult]::new('--server', '--server', [CompletionResultType]::ParameterName, 'Nexxara''s address (default: Settings, else production)')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;publish;nexxara;upload' {
            [CompletionResult]::new('--edition', '--edition', [CompletionResultType]::ParameterName, 'The gallery''s id (from `destinations`)')
            [CompletionResult]::new('--picks', '--picks', [CompletionResultType]::ParameterName, 'Also the photos picked under this folder (a day, a segment or a library)')
            [CompletionResult]::new('--send', '--send', [CompletionResultType]::ParameterName, 'What goes: original (as it is; a RAW as its JPEG, else rendered), full (rendered with its edit), web (2560 px)')
            [CompletionResult]::new('--resume', '--resume', [CompletionResultType]::ParameterName, 'Carry on with an interrupted upload (its id from `jobs` or the end of the run)')
            [CompletionResult]::new('--server', '--server', [CompletionResultType]::ParameterName, 'Nexxara''s address (default: Settings, else production)')
            [CompletionResult]::new('--no-time', '--no-time', [CompletionResultType]::ParameterName, 'Don''t send the capture time')
            [CompletionResult]::new('--no-keywords', '--no-keywords', [CompletionResultType]::ParameterName, 'Don''t send keywords')
            [CompletionResult]::new('--share-names', '--share-names', [CompletionResultType]::ParameterName, 'Send the names of the people in each photo (People; off unless asked for)')
            [CompletionResult]::new('--no-quality', '--no-quality', [CompletionResultType]::ParameterName, 'Don''t send quality scores')
            [CompletionResult]::new('--no-faces', '--no-faces', [CompletionResultType]::ParameterName, 'Don''t send face counts and boxes')
            [CompletionResult]::new('--no-captions', '--no-captions', [CompletionResultType]::ParameterName, 'Don''t send titles and captions')
            [CompletionResult]::new('--no-ai', '--no-ai', [CompletionResultType]::ParameterName, 'Don''t let Nexxara''s AI describe what Siftshot didn''t send')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'Progress and the report as JSON lines')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;publish;nexxara;jobs' {
            [CompletionResult]::new('--server', '--server', [CompletionResultType]::ParameterName, 'Nexxara''s address (default: Settings, else production)')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;publish;nexxara;help' {
            [CompletionResult]::new('signin', 'signin', [CompletionResultType]::ParameterValue, 'Sign in: shows a code to approve on Nexxara (opens it in the browser); the token goes in the keychain')
            [CompletionResult]::new('signout', 'signout', [CompletionResultType]::ParameterValue, 'Forget the sign-in on this computer (revoke it in your Nexxara profile''s Connected apps)')
            [CompletionResult]::new('status', 'status', [CompletionResultType]::ParameterValue, 'Who you''re signed in as')
            [CompletionResult]::new('destinations', 'destinations', [CompletionResultType]::ParameterValue, 'The galleries (company › event › edition) you can upload to')
            [CompletionResult]::new('upload', 'upload', [CompletionResultType]::ParameterValue, 'Upload photos (or the picks under a folder) to a gallery, with the metadata you allow. Resumable')
            [CompletionResult]::new('jobs', 'jobs', [CompletionResultType]::ParameterValue, 'Uploads that didn''t finish (to --resume)')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;publish;nexxara;help;signin' {
            break
        }
        'siftshot;publish;nexxara;help;signout' {
            break
        }
        'siftshot;publish;nexxara;help;status' {
            break
        }
        'siftshot;publish;nexxara;help;destinations' {
            break
        }
        'siftshot;publish;nexxara;help;upload' {
            break
        }
        'siftshot;publish;nexxara;help;jobs' {
            break
        }
        'siftshot;publish;nexxara;help;help' {
            break
        }
        'siftshot;publish;help' {
            [CompletionResult]::new('nexxara', 'nexxara', [CompletionResultType]::ParameterValue, 'Nexxara: event galleries (https://nexxara.media unless --server or Settings say otherwise)')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;publish;help;nexxara' {
            [CompletionResult]::new('signin', 'signin', [CompletionResultType]::ParameterValue, 'Sign in: shows a code to approve on Nexxara (opens it in the browser); the token goes in the keychain')
            [CompletionResult]::new('signout', 'signout', [CompletionResultType]::ParameterValue, 'Forget the sign-in on this computer (revoke it in your Nexxara profile''s Connected apps)')
            [CompletionResult]::new('status', 'status', [CompletionResultType]::ParameterValue, 'Who you''re signed in as')
            [CompletionResult]::new('destinations', 'destinations', [CompletionResultType]::ParameterValue, 'The galleries (company › event › edition) you can upload to')
            [CompletionResult]::new('upload', 'upload', [CompletionResultType]::ParameterValue, 'Upload photos (or the picks under a folder) to a gallery, with the metadata you allow. Resumable')
            [CompletionResult]::new('jobs', 'jobs', [CompletionResultType]::ParameterValue, 'Uploads that didn''t finish (to --resume)')
            break
        }
        'siftshot;publish;help;nexxara;signin' {
            break
        }
        'siftshot;publish;help;nexxara;signout' {
            break
        }
        'siftshot;publish;help;nexxara;status' {
            break
        }
        'siftshot;publish;help;nexxara;destinations' {
            break
        }
        'siftshot;publish;help;nexxara;upload' {
            break
        }
        'siftshot;publish;help;nexxara;jobs' {
            break
        }
        'siftshot;publish;help;help' {
            break
        }
        'siftshot;places' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('status', 'status', [CompletionResultType]::ParameterValue, 'Whether place names are installed, which version and how many places')
            [CompletionResult]::new('lookup', 'lookup', [CompletionResultType]::ParameterValue, 'The place nearest a latitude and longitude (decimal degrees; south and west negative)')
            [CompletionResult]::new('find', 'find', [CompletionResultType]::ParameterValue, 'A place by name ("Lisbon", "São Paulo"): the most populous of that name')
            [CompletionResult]::new('list', 'list', [CompletionResultType]::ParameterValue, 'Shots with a location and the place nearest each (from the library''s catalog)')
            [CompletionResult]::new('tag', 'tag', [CompletionResultType]::ParameterValue, 'Write each photo''s place (City, State, Country, Country Code) into the library and its Lightroom sidecar, from its GPS. A place you, Lightroom or another app set is never replaced')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;places;status' {
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;places;lookup' {
            [CompletionResult]::new('--km', '--km', [CompletionResultType]::ParameterName, 'Only places this close, km')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;places;find' {
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;places;list' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;places;tag' {
            [CompletionResult]::new('-n', '-n', [CompletionResultType]::ParameterName, 'Say what would be tagged; write nothing')
            [CompletionResult]::new('--dry-run', '--dry-run', [CompletionResultType]::ParameterName, 'Say what would be tagged; write nothing')
            [CompletionResult]::new('--json', '--json', [CompletionResultType]::ParameterName, 'json')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;places;help' {
            [CompletionResult]::new('status', 'status', [CompletionResultType]::ParameterValue, 'Whether place names are installed, which version and how many places')
            [CompletionResult]::new('lookup', 'lookup', [CompletionResultType]::ParameterValue, 'The place nearest a latitude and longitude (decimal degrees; south and west negative)')
            [CompletionResult]::new('find', 'find', [CompletionResultType]::ParameterValue, 'A place by name ("Lisbon", "São Paulo"): the most populous of that name')
            [CompletionResult]::new('list', 'list', [CompletionResultType]::ParameterValue, 'Shots with a location and the place nearest each (from the library''s catalog)')
            [CompletionResult]::new('tag', 'tag', [CompletionResultType]::ParameterValue, 'Write each photo''s place (City, State, Country, Country Code) into the library and its Lightroom sidecar, from its GPS. A place you, Lightroom or another app set is never replaced')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;places;help;status' {
            break
        }
        'siftshot;places;help;lookup' {
            break
        }
        'siftshot;places;help;find' {
            break
        }
        'siftshot;places;help;list' {
            break
        }
        'siftshot;places;help;tag' {
            break
        }
        'siftshot;places;help;help' {
            break
        }
        'siftshot;people' {
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('setup', 'setup', [CompletionResultType]::ParameterValue, 'Switch People on (answering whether you use siftshot for paid or commercial work: "no" uses ArcFace, whose licence is non-commercial research use; "yes" uses SFace) or off')
            [CompletionResult]::new('index', 'index', [CompletionResultType]::ParameterValue, 'Find and group the faces in photos not looked at yet (the app does this in the background)')
            [CompletionResult]::new('list', 'list', [CompletionResultType]::ParameterValue, 'List the people found, most photographed first')
            [CompletionResult]::new('name', 'name', [CompletionResultType]::ParameterValue, 'Name a person (by number from `list`, or their current name); an empty name clears it')
            [CompletionResult]::new('merge', 'merge', [CompletionResultType]::ParameterValue, 'Merge people who are the same person into the first one named')
            [CompletionResult]::new('forget', 'forget', [CompletionResultType]::ParameterValue, 'Forget one person (their name, grouping and faces), or with --all every face, vector, crop and name of the library')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;people;setup' {
            [CompletionResult]::new('--commercial', '--commercial', [CompletionResultType]::ParameterName, 'Do you use siftshot for paid or commercial work? yes or no')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;people;index' {
            [CompletionResult]::new('--limit', '--limit', [CompletionResultType]::ParameterName, 'At most this many photos this run')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;people;list' {
            [CompletionResult]::new('--all', '--all', [CompletionResultType]::ParameterName, 'Also list hidden people')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;people;name' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;people;merge' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;people;forget' {
            [CompletionResult]::new('--library', '--library', [CompletionResultType]::ParameterName, 'library')
            [CompletionResult]::new('--all', '--all', [CompletionResultType]::ParameterName, 'all')
            [CompletionResult]::new('-y', '-y', [CompletionResultType]::ParameterName, 'Don''t ask "are you sure?"')
            [CompletionResult]::new('--yes', '--yes', [CompletionResultType]::ParameterName, 'Don''t ask "are you sure?"')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;people;help' {
            [CompletionResult]::new('setup', 'setup', [CompletionResultType]::ParameterValue, 'Switch People on (answering whether you use siftshot for paid or commercial work: "no" uses ArcFace, whose licence is non-commercial research use; "yes" uses SFace) or off')
            [CompletionResult]::new('index', 'index', [CompletionResultType]::ParameterValue, 'Find and group the faces in photos not looked at yet (the app does this in the background)')
            [CompletionResult]::new('list', 'list', [CompletionResultType]::ParameterValue, 'List the people found, most photographed first')
            [CompletionResult]::new('name', 'name', [CompletionResultType]::ParameterValue, 'Name a person (by number from `list`, or their current name); an empty name clears it')
            [CompletionResult]::new('merge', 'merge', [CompletionResultType]::ParameterValue, 'Merge people who are the same person into the first one named')
            [CompletionResult]::new('forget', 'forget', [CompletionResultType]::ParameterValue, 'Forget one person (their name, grouping and faces), or with --all every face, vector, crop and name of the library')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;people;help;setup' {
            break
        }
        'siftshot;people;help;index' {
            break
        }
        'siftshot;people;help;list' {
            break
        }
        'siftshot;people;help;name' {
            break
        }
        'siftshot;people;help;merge' {
            break
        }
        'siftshot;people;help;forget' {
            break
        }
        'siftshot;people;help;help' {
            break
        }
        'siftshot;xmp' {
            [CompletionResult]::new('--ai-tags', '--ai-tags', [CompletionResultType]::ParameterName, 'Also write AI tags as keywords under "siftshot" (default: the saved setting)')
            [CompletionResult]::new('-n', '-n', [CompletionResultType]::ParameterName, 'List exactly which sidecars would be created or changed; write nothing')
            [CompletionResult]::new('--dry-run', '--dry-run', [CompletionResultType]::ParameterName, 'List exactly which sidecars would be created or changed; write nothing')
            [CompletionResult]::new('-h', '-h', [CompletionResultType]::ParameterName, 'Print help')
            [CompletionResult]::new('--help', '--help', [CompletionResultType]::ParameterName, 'Print help')
            break
        }
        'siftshot;help' {
            [CompletionResult]::new('import', 'import', [CompletionResultType]::ParameterValue, 'Import a card (auto-detected if SOURCE is omitted) or any folder')
            [CompletionResult]::new('organize', 'organize', [CompletionResultType]::ParameterValue, 'Move an existing folder (e.g. an old DCIM dump) into the dated library layout. Duplicates already in the library are left where they are and reported')
            [CompletionResult]::new('merge', 'merge', [CompletionResultType]::ParameterValue, 'Merge old camera dumps (100MSDCF, DCIM…) into the library, exports beside it, keeping a Lightroom Classic catalog pointing at everything that moves')
            [CompletionResult]::new('cull', 'cull', [CompletionResultType]::ParameterValue, 'Find stacks (bursts, brackets), blurry frames, misfires, closed eyes and soft faces in a folder; suggest picks')
            [CompletionResult]::new('coverage', 'coverage', [CompletionResultType]::ParameterValue, 'Who must appear in a shoot and who has no sharp, eyes-open keeper yet (People''s names, the cull''s eyes and focus, your picks). DAY is a library day folder; without --names, its saved list')
            [CompletionResult]::new('stack', 'stack', [CompletionResultType]::ParameterValue, 'Stack photos by hand (the first, or --top, stands for them); they leave any stack they were in')
            [CompletionResult]::new('unstack', 'unstack', [CompletionResultType]::ParameterValue, 'Take photos out of their stacks (yours, a burst, a tool''s); they stay out of automatic stacks')
            [CompletionResult]::new('clocks', 'clocks', [CompletionResultType]::ParameterValue, 'Camera clocks: line up a second body from one moment both saw, so bursts and culling work across cameras. `clocks LIBRARY` lists the offsets')
            [CompletionResult]::new('profile', 'profile', [CompletionResultType]::ParameterValue, 'Your culling profile (the taste model suggestions follow): show it, reset it, save it to a file or use one from another computer or a second shooter. One file, no account')
            [CompletionResult]::new('dust', 'dust', [CompletionResultType]::ParameterValue, 'Find sensor dust: per camera body, specks that stay put across a day''s photos (smooth areas only). DIR is a day folder or a library (every day in it). Results are cached in the library''s .siftshot')
            [CompletionResult]::new('picks', 'picks', [CompletionResultType]::ParameterValue, 'Trace exports back to their originals (your picks) and report per shoot / per day')
            [CompletionResult]::new('search', 'search', [CompletionResultType]::ParameterValue, 'Search the library as the app''s search box does: "sharp picks of Anna at the beach, 85mm, 2025" is read into filters (people, flags, stars, labels, dates, camera, focal length, sharp) and words, found in names, keywords, captions, places and text in the picture, then by what the pictures look like (the AI, when installed)')
            [CompletionResult]::new('similar', 'similar', [CompletionResultType]::ParameterValue, 'Shots that look like a photo, or with --duplicates near-duplicates across the library (alike and taken close together), each group with the one to keep')
            [CompletionResult]::new('collections', 'collections', [CompletionResultType]::ParameterValue, 'Smart collections: saved queries over flags, stars, labels, dates, camera, lens, text, people')
            [CompletionResult]::new('duplicates', 'duplicates', [CompletionResultType]::ParameterValue, 'The same photo in several places: exact copies (by content) across the library, every other catalogued library that''s plugged in, and the folders or cards given; with --near, also look-alikes taken close together in the library (needs the AI index). Shows only: nothing is ever deleted')
            [CompletionResult]::new('stats', 'stats', [CompletionResultType]::ParameterValue, 'What the library was shot with and what was kept: cameras, lenses and focal lengths by photo count, each with its keep rate (picks among flagged photos). From the catalog; reads no photo')
            [CompletionResult]::new('catalog', 'catalog', [CompletionResultType]::ParameterValue, 'Refresh the library''s catalog (kept off the drive, for browsing it unplugged), or with --offline list the libraries that aren''t plugged in')
            [CompletionResult]::new('reattach', 'reattach', [CompletionResultType]::ParameterValue, 'Find photos moved or renamed outside Siftshot (Finder, Explorer) and carry their edits, marks, faces and the rest to where they are now. Exact matches by content only; the app and `catalog` do this by themselves')
            [CompletionResult]::new('keywords', 'keywords', [CompletionResultType]::ParameterValue, 'Keywords (hierarchical: "Places|Sydney") and IPTC fields of photos, written to their Lightroom sidecars')
            [CompletionResult]::new('index', 'index', [CompletionResultType]::ParameterValue, 'Local AI: embed the library (SigLIP 2), learn your taste from your exports and flags, tag photos')
            [CompletionResult]::new('exports-reorg', 'exports-reorg', [CompletionResultType]::ParameterValue, 'File exports as {year}/{date} {Shoot}/… (dates from the photos) and optionally name library days after the shoots exported from them. Lightroom is kept in sync')
            [CompletionResult]::new('watch', 'watch', [CompletionResultType]::ParameterValue, 'Wait for a camera card in the terminal and offer to import it (what the tray does)')
            [CompletionResult]::new('tether', 'tether', [CompletionResultType]::ParameterValue, 'Receive shots from the camera as you take them and file them like a card import: its FTP transfer (Wi-Fi, LAN, USB-LAN), and any camera plugged in over USB (Windows, macOS)')
            [CompletionResult]::new('segment', 'segment', [CompletionResultType]::ParameterValue, 'A day''s segments: numbered sub-folders ("01 Ceremony", "02") started while tethered, named now or later')
            [CompletionResult]::new('config', 'config', [CompletionResultType]::ParameterValue, 'Show the saved presets and where they live')
            [CompletionResult]::new('sync', 'sync', [CompletionResultType]::ParameterValue, 'Main library ⇄ travel machine over the home network (see `siftshot sync --help`)')
            [CompletionResult]::new('components', 'components', [CompletionResultType]::ParameterValue, 'Check for (and with --install, fetch) the latest ffmpeg, AI runtime (CUDA on NVIDIA) and AI model')
            [CompletionResult]::new('info', 'info', [CompletionResultType]::ParameterValue, 'Show what siftshot reads from files: kind, shot time and where it came from, the lens and its correction; for a folder, the lenses its photos were shot with')
            [CompletionResult]::new('tools', 'tools', [CompletionResultType]::ParameterValue, 'External tools that follow Siftshot''s tool contract (clean-backdrop, …): list, describe, install, run, check')
            [CompletionResult]::new('publish', 'publish', [CompletionResultType]::ParameterValue, 'Publish photos to a website: Nexxara galleries (sign in, list galleries, upload picks with their metadata)')
            [CompletionResult]::new('places', 'places', [CompletionResultType]::ParameterValue, 'Where photos were taken: place names from GPS, offline (GeoNames), and tagging photos with them')
            [CompletionResult]::new('people', 'people', [CompletionResultType]::ParameterValue, 'People: faces recognised and grouped into persons, all on this computer (see `siftshot people --help`)')
            [CompletionResult]::new('xmp', 'xmp', [CompletionResultType]::ParameterValue, 'Write your flags and edits into the XMP sidecars Lightroom Classic reads (a library or a folder in one)')
            [CompletionResult]::new('help', 'help', [CompletionResultType]::ParameterValue, 'Print this message or the help of the given subcommand(s)')
            break
        }
        'siftshot;help;import' {
            break
        }
        'siftshot;help;organize' {
            break
        }
        'siftshot;help;merge' {
            break
        }
        'siftshot;help;cull' {
            break
        }
        'siftshot;help;coverage' {
            break
        }
        'siftshot;help;stack' {
            break
        }
        'siftshot;help;unstack' {
            break
        }
        'siftshot;help;clocks' {
            [CompletionResult]::new('match', 'match', [CompletionResultType]::ParameterValue, 'REFERENCE and OTHER show the same moment from two bodies: OTHER''s body clock is moved to match')
            [CompletionResult]::new('reset', 'reset', [CompletionResultType]::ParameterValue, 'Forget every offset')
            break
        }
        'siftshot;help;clocks;match' {
            break
        }
        'siftshot;help;clocks;reset' {
            break
        }
        'siftshot;help;profile' {
            [CompletionResult]::new('reset', 'reset', [CompletionResultType]::ParameterValue, 'Forget what it learned: it learns again only from picks made from now on')
            [CompletionResult]::new('export', 'export', [CompletionResultType]::ParameterValue, 'Save the profile to FILE')
            [CompletionResult]::new('import', 'import', [CompletionResultType]::ParameterValue, 'Use the profile in FILE (it stays as it is until learning is switched on)')
            [CompletionResult]::new('learn', 'learn', [CompletionResultType]::ParameterValue, 'Learn from this library''s picks (on) or keep the profile as it is (off)')
            break
        }
        'siftshot;help;profile;reset' {
            break
        }
        'siftshot;help;profile;export' {
            break
        }
        'siftshot;help;profile;import' {
            break
        }
        'siftshot;help;profile;learn' {
            break
        }
        'siftshot;help;dust' {
            break
        }
        'siftshot;help;picks' {
            break
        }
        'siftshot;help;search' {
            break
        }
        'siftshot;help;similar' {
            break
        }
        'siftshot;help;collections' {
            [CompletionResult]::new('list', 'list', [CompletionResultType]::ParameterValue, 'List saved collections')
            [CompletionResult]::new('add', 'add', [CompletionResultType]::ParameterValue, 'Save a collection (replaces one of the same name)')
            [CompletionResult]::new('show', 'show', [CompletionResultType]::ParameterValue, 'The shots in a collection (by name or id), or in an unsaved query')
            [CompletionResult]::new('remove', 'remove', [CompletionResultType]::ParameterValue, 'Delete a collection (by name or id)')
            break
        }
        'siftshot;help;collections;list' {
            break
        }
        'siftshot;help;collections;add' {
            break
        }
        'siftshot;help;collections;show' {
            break
        }
        'siftshot;help;collections;remove' {
            break
        }
        'siftshot;help;duplicates' {
            break
        }
        'siftshot;help;stats' {
            break
        }
        'siftshot;help;catalog' {
            break
        }
        'siftshot;help;reattach' {
            break
        }
        'siftshot;help;keywords' {
            break
        }
        'siftshot;help;index' {
            break
        }
        'siftshot;help;exports-reorg' {
            break
        }
        'siftshot;help;watch' {
            break
        }
        'siftshot;help;tether' {
            break
        }
        'siftshot;help;segment' {
            [CompletionResult]::new('list', 'list', [CompletionResultType]::ParameterValue, 'List a day''s segments')
            [CompletionResult]::new('rename', 'rename', [CompletionResultType]::ParameterValue, 'Name (or rename) segment NUMBER of a day: "02" → "02 Portraits - Botanic Garden". Lightroom is kept in sync')
            break
        }
        'siftshot;help;segment;list' {
            break
        }
        'siftshot;help;segment;rename' {
            break
        }
        'siftshot;help;config' {
            break
        }
        'siftshot;help;sync' {
            [CompletionResult]::new('status', 'status', [CompletionResultType]::ParameterValue, 'Show this computer''s role, its main library / travel machines, and main libraries on the network')
            [CompletionResult]::new('role', 'role', [CompletionResultType]::ParameterValue, 'Make this computer the main library (others send to it) or a travel machine, or neither')
            [CompletionResult]::new('serve', 'serve', [CompletionResultType]::ParameterValue, 'Main library: serve travel machines (and show a pairing code) until Ctrl+C')
            [CompletionResult]::new('pair', 'pair', [CompletionResultType]::ParameterValue, 'Travel machine: pair with a main library using the code it shows. ADDR is host:port, or blank to find it')
            [CompletionResult]::new('push', 'push', [CompletionResultType]::ParameterValue, 'Travel machine: send everything new to the main library, then (if you say so) free the space')
            break
        }
        'siftshot;help;sync;status' {
            break
        }
        'siftshot;help;sync;role' {
            break
        }
        'siftshot;help;sync;serve' {
            break
        }
        'siftshot;help;sync;pair' {
            break
        }
        'siftshot;help;sync;push' {
            break
        }
        'siftshot;help;components' {
            break
        }
        'siftshot;help;info' {
            break
        }
        'siftshot;help;tools' {
            [CompletionResult]::new('list', 'list', [CompletionResultType]::ParameterValue, 'Tools that can run here, and the ones Siftshot can install')
            [CompletionResult]::new('describe', 'describe', [CompletionResultType]::ParameterValue, 'What a tool takes, its parameters and presets, and what hardware it can use here')
            [CompletionResult]::new('install', 'install', [CompletionResultType]::ParameterValue, 'Install (or update) a known tool through the uv component, then download its models')
            [CompletionResult]::new('run', 'run', [CompletionResultType]::ParameterValue, 'Run a tool over photos; outputs are new files next to them, recorded against their originals')
            [CompletionResult]::new('check', 'check', [CompletionResultType]::ParameterValue, 'The tool contract''s conformance check: describe, a preview, a run, a cancel')
            [CompletionResult]::new('fake', 'fake', [CompletionResultType]::ParameterValue, 'Siftshot''s own test tool (follows the contract; for tests)')
            break
        }
        'siftshot;help;tools;list' {
            break
        }
        'siftshot;help;tools;describe' {
            break
        }
        'siftshot;help;tools;install' {
            break
        }
        'siftshot;help;tools;run' {
            break
        }
        'siftshot;help;tools;check' {
            break
        }
        'siftshot;help;tools;fake' {
            break
        }
        'siftshot;help;publish' {
            [CompletionResult]::new('nexxara', 'nexxara', [CompletionResultType]::ParameterValue, 'Nexxara: event galleries (https://nexxara.media unless --server or Settings say otherwise)')
            break
        }
        'siftshot;help;publish;nexxara' {
            [CompletionResult]::new('signin', 'signin', [CompletionResultType]::ParameterValue, 'Sign in: shows a code to approve on Nexxara (opens it in the browser); the token goes in the keychain')
            [CompletionResult]::new('signout', 'signout', [CompletionResultType]::ParameterValue, 'Forget the sign-in on this computer (revoke it in your Nexxara profile''s Connected apps)')
            [CompletionResult]::new('status', 'status', [CompletionResultType]::ParameterValue, 'Who you''re signed in as')
            [CompletionResult]::new('destinations', 'destinations', [CompletionResultType]::ParameterValue, 'The galleries (company › event › edition) you can upload to')
            [CompletionResult]::new('upload', 'upload', [CompletionResultType]::ParameterValue, 'Upload photos (or the picks under a folder) to a gallery, with the metadata you allow. Resumable')
            [CompletionResult]::new('jobs', 'jobs', [CompletionResultType]::ParameterValue, 'Uploads that didn''t finish (to --resume)')
            break
        }
        'siftshot;help;publish;nexxara;signin' {
            break
        }
        'siftshot;help;publish;nexxara;signout' {
            break
        }
        'siftshot;help;publish;nexxara;status' {
            break
        }
        'siftshot;help;publish;nexxara;destinations' {
            break
        }
        'siftshot;help;publish;nexxara;upload' {
            break
        }
        'siftshot;help;publish;nexxara;jobs' {
            break
        }
        'siftshot;help;places' {
            [CompletionResult]::new('status', 'status', [CompletionResultType]::ParameterValue, 'Whether place names are installed, which version and how many places')
            [CompletionResult]::new('lookup', 'lookup', [CompletionResultType]::ParameterValue, 'The place nearest a latitude and longitude (decimal degrees; south and west negative)')
            [CompletionResult]::new('find', 'find', [CompletionResultType]::ParameterValue, 'A place by name ("Lisbon", "São Paulo"): the most populous of that name')
            [CompletionResult]::new('list', 'list', [CompletionResultType]::ParameterValue, 'Shots with a location and the place nearest each (from the library''s catalog)')
            [CompletionResult]::new('tag', 'tag', [CompletionResultType]::ParameterValue, 'Write each photo''s place (City, State, Country, Country Code) into the library and its Lightroom sidecar, from its GPS. A place you, Lightroom or another app set is never replaced')
            break
        }
        'siftshot;help;places;status' {
            break
        }
        'siftshot;help;places;lookup' {
            break
        }
        'siftshot;help;places;find' {
            break
        }
        'siftshot;help;places;list' {
            break
        }
        'siftshot;help;places;tag' {
            break
        }
        'siftshot;help;people' {
            [CompletionResult]::new('setup', 'setup', [CompletionResultType]::ParameterValue, 'Switch People on (answering whether you use siftshot for paid or commercial work: "no" uses ArcFace, whose licence is non-commercial research use; "yes" uses SFace) or off')
            [CompletionResult]::new('index', 'index', [CompletionResultType]::ParameterValue, 'Find and group the faces in photos not looked at yet (the app does this in the background)')
            [CompletionResult]::new('list', 'list', [CompletionResultType]::ParameterValue, 'List the people found, most photographed first')
            [CompletionResult]::new('name', 'name', [CompletionResultType]::ParameterValue, 'Name a person (by number from `list`, or their current name); an empty name clears it')
            [CompletionResult]::new('merge', 'merge', [CompletionResultType]::ParameterValue, 'Merge people who are the same person into the first one named')
            [CompletionResult]::new('forget', 'forget', [CompletionResultType]::ParameterValue, 'Forget one person (their name, grouping and faces), or with --all every face, vector, crop and name of the library')
            break
        }
        'siftshot;help;people;setup' {
            break
        }
        'siftshot;help;people;index' {
            break
        }
        'siftshot;help;people;list' {
            break
        }
        'siftshot;help;people;name' {
            break
        }
        'siftshot;help;people;merge' {
            break
        }
        'siftshot;help;people;forget' {
            break
        }
        'siftshot;help;xmp' {
            break
        }
        'siftshot;help;help' {
            break
        }
    })

    $completions.Where{ $_.CompletionText -like "$wordToComplete*" } |
        Sort-Object -Property ListItemText
}

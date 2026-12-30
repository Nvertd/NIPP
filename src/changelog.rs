//! Versions: major.minor.patch, where major is a big change, minor adds
//! features and patch fixes something. Before a release come the stages
//! Alpha, Beta and RC (release candidate).

pub const VERSION: &str = "1.0.0";
/// Empty for a release.
pub const STAGE: &str = "Beta 1";

pub struct Entry {
    pub date: &'static str,
    pub version: &'static str,
    pub stage: &'static str,
    /// Major, Feature or Fix.
    pub kind: &'static str,
    pub text: &'static str,
}

const fn alpha(stage: &'static str, text: &'static str) -> Entry {
    Entry { date: "Dec 27, 2026", version: "1.0.0", stage, kind: "Major", text }
}

/// Newest first. Versions before Alpha 15 were a clickable mockup.
pub const ENTRIES: &[Entry] = &[
    Entry {
        date: "Dec 30, 2026",
        version: "1.0.0",
        stage: "Beta 1",
        kind: "Major",
        text: "The first beta: the same as Alpha 21.3, ready to be tried by more people",
    },
    Entry {
        date: "Dec 30, 2026",
        version: "1.0.0",
        stage: "Alpha 21.3",
        kind: "Feature",
        text: "Names and folders can hold the export format. On UV/IR Convert, After WB and After swap have a border in \
               the colors they are about, and the export settings in short also show the size and the photo data",
    },
    Entry {
        date: "Dec 30, 2026",
        version: "1.0.0",
        stage: "Alpha 21.2",
        kind: "Feature",
        text: "Export can use the JPEG that the camera put in a RAW photo, where it is large enough. At full size it is \
               copied as it is. The settings in short on UV/IR Convert show the real folder and name of the new file",
    },
    Entry {
        date: "Dec 30, 2026",
        version: "1.0.0",
        stage: "Alpha 21.1",
        kind: "Feature",
        text: "TIFF, PNG, PSD and WebP photos can be opened. Converted files note what was done to them, so Channel swap \
               has a value for them in Rename, Copy, Move and Export too, and it comes in four lengths. The aperture \
               has a cursive f, the button for jobs has a thin line that shows how far a job is, and Send to can \
               select all photos. Dragging the line between before and after no longer magnifies",
    },
    Entry {
        date: "Dec 30, 2026",
        version: "1.0.0",
        stage: "Alpha 21",
        kind: "Major",
        text: "UV/IR Convert and Export work. Convert sets the white balance, swaps color channels and shows before and \
               after, side by side or with a line to drag. Export writes TIFF, PSD, PNG, JPEG and WebP, with color \
               space, size, sharpening and photo data to choose, and shows the folders as they will be. Both share \
               their presets, estimate how large the files get and work on several photos at once. LibRaw decodes the \
               RAWs, and nothing else has to be installed",
    },
    Entry {
        date: "Dec 30, 2026",
        version: "1.0.0",
        stage: "Alpha 20.1",
        kind: "Feature",
        text: "The small bar for running jobs is at the top now, in the same place on every page. The speed graph moves \
               smoothly. Path and name shows the file ending in gray, where it can't be changed by accident, and there \
               is more room between tokens to put the cursor",
    },
    Entry {
        date: "Dec 29, 2026",
        version: "1.0.0",
        stage: "Alpha 20",
        kind: "Major",
        text: "File Operations is a page of its own with Rename, Copy, Move and Delete. Copy and Move check every photo \
               after writing it, show the folders before and after, build paths and names from tokens, keep presets, \
               and ask first when a name is taken. A transfer window shows speed and time left, with a queue and a \
               history. A job can be paused, stopped and gone on with later, also after a card was pulled out. Photos \
               in a job are locked until each is done. Home shows how many photos were copied and where to. Delete \
               has more choices, the Recycle Bin too. The white lines in the timeline are gone",
    },
    Entry {
        date: "Dec 29, 2026",
        version: "1.0.0",
        stage: "Alpha 19",
        kind: "Major",
        text: "New home page: cards and drives show up by themselves, several cards or folders open together, and \
               Recent goes on where you left off. Cull is now the Photos page, with Send to and Delete at the top and \
               a marking bar that can be hidden. The bottom strip fits all photos of a group, in several rows if there \
               is room. For several cards: filters, clocks that can be matched, and photos on two cards show once. A \
               button says why when photos load slowly. New colors and slimmer controls",
    },
    Entry {
        date: "Dec 28, 2026",
        version: "1.0.0",
        stage: "Alpha 18",
        kind: "Major",
        text: "The line above the photo can show what you choose: open it, press Edit and drag values onto it, along \
               it or off it. Deleting and renaming show their progress and can be cancelled, with a list of what was \
               changed until then. Clear filters is near the top of the filters, orange when any is on. The timeline \
               has marks for days and even times. Keys can be searched by name or key. The strips always show their \
               scroll bars. JPEGs keep their creation date when marks are saved",
    },
    Entry {
        date: "Dec 28, 2026",
        version: "1.0.0",
        stage: "Alpha 17",
        kind: "Major",
        text: "File Operations deletes rejected, unmarked or non-keep photos, and renames photos with tokens or by \
               search and replace, with a preview and undo. It works on the photos you selected. The home page holds \
               still while a folder loads, and shows the times at once. Ctrl, Shift and Alt, left or right, can be \
               keys of their own. The strip of groups follows the selected one, with a pencil on reviewed stacks. \
               The gray area around a photo no longer magnifies",
    },
    Entry {
        date: "Dec 28, 2026",
        version: "1.0.0",
        stage: "Alpha 16",
        kind: "Major",
        text: "Folders open much faster, and the timeline shows while they load. The whole stack in view loads ahead, \
               and the first photos of the stacks around it. Every key can be changed, in a settings window with \
               sections. Magnify stays on from stack to stack and can go to the mouse, the center, an edge or a \
               corner. A small button clears keep or reject, and a dot shows which stacks have marked photos",
    },
    Entry {
        date: "Dec 28, 2026",
        version: "1.0.0",
        stage: "Alpha 15",
        kind: "Major",
        text: "The first real program: the home page and Cull work with your own photos, save marks for Lightroom and \
               Capture One, and delete rejects for good. Bursts and exposure brackets are found from what the camera \
               saved. UV/IR Convert, focus stacks and panoramas come later",
    },
    alpha(
        "Alpha 14",
        "Groups and stacks are decided by the program alone, so splitting, joining and stacking by hand \
         are gone. Stacks are narrower in the filmstrip, and the groups at the right show no text",
    ),
    alpha(
        "Alpha 13",
        "What you tick in the filter panel also shows as a rule under Advanced, and the other way around. \
         Groups have a small mark with their number of photos. Holding to magnify glides faster, without \
         the dot",
    ),
    alpha(
        "Alpha 12",
        "Click the gray area around the photos to deselect. The row with the stack icons is shorter, and \
         names, stars and color tags take less room on the thumbnails",
    ),
    alpha(
        "Alpha 11",
        "Filters can be set rule by rule, such as a file name that contains a word, and the filter panel \
         is more compact. While you hold to magnify, moving the mouse glides over the photo, faster the \
         further you move",
    ),
    alpha(
        "Alpha 10",
        "Drag a box in the grid to select: left button for photos fully inside it, right button for every \
         photo it touches. Photos of the same scene are called a group everywhere, named on a tab above \
         them. Stacks are narrower in the filmstrip",
    ),
    alpha(
        "Alpha 9",
        "A stack takes one space in the grid, and stacks and groups can be collapsed or expanded. Hold \
         the mouse button to magnify, with the size set on the magnify button. More color tags, in a \
         tidier marking bar",
    ),
    alpha(
        "Alpha 8",
        "Stacks overlap in the grid and filmstrip, and open the photo you point at. In the grid their \
         data shows beside them. The home page summary moved above the timeline",
    ),
    alpha(
        "Alpha 7",
        "Scenes are the groups now, with their stacks marked in the filmstrip. Settings open on their \
         buttons, keywords can go on to the next photo, and the home page summary is easier to read",
    ),
    alpha(
        "Alpha 6",
        "Brackets, focus stacks and panoramas beside bursts, grouped into scenes, with a settings page. A \
         scrubbing preview and summary on the home page, and a tidier bottom bar",
    ),
    alpha(
        "Alpha 5",
        "A home page for choosing photos and tools, thumbnail sizes, grouping settings, all photo data in \
         one click, filters you can rearrange, and deleting rejects",
    ),
    alpha(
        "Alpha 4",
        "Separate, resizable sections, a filter panel in every tool, keywords beside the ratings, and \
         settings for moving between groups",
    ),
    alpha(
        "Alpha 3",
        "Burst groups, stars, color labels, keywords, filters and a zoom menu in Cull. Convert is now \
         UV/IR Convert",
    ),
    alpha("Alpha 2", "Cull only culls: no color swap there, no marking in Convert, icons for grid and photo view"),
    alpha("Alpha 1", "Cull and Convert in one app, as a clickable mockup"),
];

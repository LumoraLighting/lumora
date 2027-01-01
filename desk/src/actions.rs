//! Everything the desk can do, in one list.
//!
//! Buttons, keys, the command line and later macros and AI all use these. A
//! command that is not here is refused, so that nothing can be left out. The help
//! and the field that finds things are made from the list.

use crate::words::Taken;
use serde_json::{json, Value};

/// What an action is for. The help and the page show them by this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Play,
    Select,
    Values,
    Effects,
    Cues,
    Things,
    Rig,
    File,
    /// It only tells something.
    Tell,
}

impl Kind {
    pub const ALL: [Kind; 9] = [
        Kind::Play,
        Kind::Select,
        Kind::Values,
        Kind::Effects,
        Kind::Cues,
        Kind::Things,
        Kind::Rig,
        Kind::File,
        Kind::Tell,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Play => "Play",
            Kind::Select => "Select",
            Kind::Values => "Values",
            Kind::Effects => "Effects and tempo",
            Kind::Cues => "Cues and lists",
            Kind::Things => "Names, notes and tags",
            Kind::Rig => "Patch and network",
            Kind::File => "File and plugins",
            Kind::Tell => "Look up",
        }
    }
}

#[derive(Debug)]
pub struct Action {
    pub kind: Kind,
    /// How it is written. Words in capitals are to be filled in, what is in
    /// brackets can be left out, and `|` is between words to choose from.
    pub form: &'static str,
    pub name: &'static str,
}

impl Action {
    /// Its first word, which says what is done.
    pub fn word(&self) -> &'static str {
        let end = self.form.find(' ').unwrap_or(self.form.len());
        &self.form[..end]
    }

    /// The part that is the same each time.
    pub fn start(&self) -> &'static str {
        let blank = |w: &str| w.starts_with('[') || w.contains('|') || is_blank(w);
        let mut end = 0;
        for word in self.form.split(' ') {
            if blank(word) {
                break;
            }
            end += word.len() + usize::from(end > 0);
        }
        &self.form[..end]
    }

    /// Whether something must be filled in.
    pub fn asks(&self) -> bool {
        let rest = self.form[self.start().len()..].trim();
        !rest.is_empty() && !rest.starts_with('[')
    }
}

/// Whether this word of a form is to be filled in.
pub fn is_blank(word: &str) -> bool {
    let word = word.trim_matches(|c| "[],".contains(c));
    !word.is_empty() && word.chars().all(|c| c.is_ascii_uppercase())
}

const fn a(kind: Kind, form: &'static str, name: &'static str) -> Action {
    Action { kind, form, name }
}

use Kind::*;
pub const ACTIONS: &[Action] = &[
    // Only for the terminal of a backup, see [`crate::follow`].
    a(
        Rig,
        "backup take [anyway]",
        "On a backup: take over from the main computer",
    ),
    // Only for the terminal of a main computer that waits for its backup.
    a(
        Rig,
        "main take [anyway]",
        "On a main computer that waits: take back the light from the backup",
    ),
    // Only the person at the computer turns one off or on.
    a(
        Tell,
        "cards",
        "Show active network cards and IPv4 addresses",
    ),
    a(
        Rig,
        "send CARD [CARD]",
        "Preview output on one or two network cards",
    ),
    a(Rig, "send off", "Ask to stop output"),
    a(Rig, "yes", "Confirm the output change just shown"),
    a(Tell, "networks", "Show the networks that are sent on"),
    a(
        Rig,
        "network 1|2 on|off",
        "Stop sending on one of two networks, to try the other",
    ),
    a(Play, "g [LIST]", "Go: start the next cue"),
    a(Play, "b [LIST]", "Back: the cue before"),
    a(Play, "c CUE [LIST]", "Start a cue"),
    a(Play, "p", "Pause or resume"),
    a(Play, "r [LIST]", "Release a cue list"),
    a(Play, "r all", "Release every cue list"),
    a(Play, "level PERCENT [LIST]", "Level of a cue list"),
    a(Play, "run MACRO", "Run a macro"),
    a(Play, "song go NUMBER", "Go to a song of the setlist"),
    a(Play, "song next", "Go to the next song"),
    a(Play, "song back", "Go to the song before"),
    a(Play, "halt [MACRO]", "Stop macros that wait"),
    a(Play, "snapshot SNAPSHOT", "Go to a snapshot"),
    a(Play, "master PERCENT", "Master"),
    a(Play, "master MASTER PERCENT", "Level of another master"),
    a(Play, "blackout [on|off]", "Blackout on or off"),
    a(
        Play,
        "freeze [on|off]",
        "Keep what is set by hand over the cues",
    ),
    a(Select, "f UNITS", "Select units, a group or cells"),
    a(Select, "f all", "Select all units"),
    a(
        Select,
        "f-reference GROUP",
        "Select a dynamic group reference",
    ),
    a(Select, "f next", "Select the next fixture"),
    a(Select, "f last", "Select the previous fixture"),
    a(
        Select,
        "select all of them",
        "Select all that next and last step through",
    ),
    a(
        Values,
        "highlight [on|off]",
        "Show the selected units at full, open and white",
    ),
    a(Values, "remdim [on|off]", "Take the other units to 0"),
    a(Select, "f none", "Select nothing"),
    a(Select, "select last", "Select what was selected before"),
    a(Select, "select active", "Select the units that are lit"),
    a(Select, "cells", "Select all cells of the selected units"),
    a(
        Select,
        "sort x|y|z [down]",
        "Sort the selection by where units hang",
    ),
    a(
        Select,
        "select floor X Y RADIUS",
        "Select units by where their beam meets the floor",
    ),
    a(Values, "ATTRIBUTE PERCENT", "Set a value"),
    a(
        Values,
        "ATTRIBUTE PERCENT thru PERCENT",
        "Spread values over the units",
    ),
    a(Values, "ATTRIBUTE DEGREES", "Set degrees, such as 45deg"),
    a(Values, "ATTRIBUTE KELVIN", "Set kelvin, such as 4000K"),
    a(Values, "ATTRIBUTE dmx NUMBER", "Set a DMX value"),
    a(
        Values,
        "ATTRIBUTE by AMOUNT",
        "Change a value from what it is now",
    ),
    a(
        Values,
        "offset ATTRIBUTE AMOUNT",
        "Lay something on top of a value, which stays there",
    ),
    a(Values, "offset [ATTRIBUTE] off", "Take offsets away"),
    a(Values, "clear", "Clear the values set by hand"),
    a(
        Values,
        "home [ATTRIBUTE]",
        "Set the selected units to their default values",
    ),
    a(
        Values,
        "sneak [SECONDS]",
        "Let go of what is set by hand on the selected units, with a fade",
    ),
    a(Values, "gel BOOK NUMBER", "Set the colour of a gel filter"),
    a(
        File,
        "gel save BOOK NUMBER [NAME]",
        "Keep the colour of the selected units in a book of your own",
    ),
    a(
        File,
        "gel import BOOK NUMBER FILE [NAME]",
        "Put the transmission of a CSV file in a book of your own",
    ),
    a(
        Tell,
        "emitter TYPE",
        "Say which emitters of a lamp type have colour data",
    ),
    a(
        File,
        "emitter import TYPE ATTRIBUTE FILE measured|manufacturer|estimated",
        "Put the spectrum of a CSV file in the colour data of a lamp type",
    ),
    a(
        Values,
        "gel blend PERCENT",
        "Move the applied gel filter from brightest to most like it",
    ),
    a(
        Tell,
        "gel check BOOK NUMBER",
        "Say how well the selected units can show a gel filter",
    ),
    a(
        Values,
        "capture",
        "Set by hand what the selected units have now",
    ),
    a(Values, "aim UNITS at X Y Z", "Aim units at a point"),
    a(Values, "aim UNITS at target NAME", "Aim units at a target"),
    a(
        Values,
        "programmer NUMBER [NAME]",
        "Work in another programmer, or make or name it",
    ),
    a(Values, "programmer new [NAME]", "Make a programmer"),
    a(
        Values,
        "programmer copy PROGRAMMER [NAME]",
        "Make a copy of a programmer and work in it",
    ),
    a(
        Values,
        "programmer merge PROGRAMMER",
        "Copy fixed values from an owned programmer into the current one",
    ),
    a(
        Values,
        "programmer give PROGRAMMER USER",
        "Give a user a copy of the values of a programmer",
    ),
    a(
        Values,
        "programmer only PROGRAMMER [SECONDS]",
        "Work in this programmer and pause the others",
    ),
    a(
        Values,
        "programmer on|pause PROGRAMMER [SECONDS]",
        "Turn a programmer on, or pause it",
    ),
    a(
        Values,
        "programmer priority PROGRAMMER PRIORITY",
        "Which programmer wins",
    ),
    a(
        Values,
        "programmer delete PROGRAMMER",
        "Delete a programmer",
    ),
    a(Values, "group-save NUMBER", "Store a numbered group"),
    a(Values, "preset-save NUMBER", "Store a numbered preset"),
    a(
        Values,
        "preset-save-part FAMILY NUMBER",
        "Store selected preset family",
    ),
    a(Values, "palette-save FAMILY NUMBER", "Store a palette"),
    a(Values, "palette-use FAMILY NUMBER", "Apply a palette"),
    a(
        Things,
        "palette-mode FAMILY NUMBER MODE",
        "Set palette apply mode",
    ),
    a(
        Things,
        "palette-name FAMILY NUMBER NAME",
        "Rename a palette",
    ),
    a(
        Things,
        "palette-colour FAMILY NUMBER COLOUR",
        "Mark a palette with a colour",
    ),
    a(
        Things,
        "palette-note FAMILY NUMBER TEXT",
        "Set a palette note",
    ),
    a(Things, "palette-tag FAMILY NUMBER TAGS", "Tag a palette"),
    a(
        Things,
        "palette-untag FAMILY NUMBER TAGS",
        "Remove palette tags",
    ),
    a(Things, "palette-move FAMILY NUMBER TO", "Move a palette"),
    a(Things, "palette-copy FAMILY NUMBER TO", "Copy a palette"),
    a(
        Things,
        "palette-delete FAMILY NUMBER",
        "Delete an unused palette",
    ),
    a(
        Tell,
        "palette-uses FAMILY NUMBER",
        "Where a palette is used",
    ),
    a(
        Tell,
        "group-reference-preview CUE GROUP [FAMILY]",
        "Preview a fixed-to-reference cue conversion",
    ),
    a(
        Values,
        "group-reference-convert CUE GROUP [FAMILY]",
        "Convert a fixed cue subset to a group reference",
    ),
    a(Things, "preset-copy NUMBER TO", "Copy a preset"),
    a(Tell, "palettes", "List palette pools"),
    a(
        Values,
        "use-part colour PRESET",
        "Use the colour values of a preset",
    ),
    a(Values, "undo", "Undo"),
    a(Values, "undo all", "Undo what anybody did last"),
    a(Values, "redo", "Redo"),
    a(
        Values,
        "group [NUMBER] NAME",
        "Save the selection as a group",
    ),
    a(
        Values,
        "preset [NUMBER] NAME [as selective|global|family|universal]",
        "Save the values as a preset",
    ),
    a(Values, "use PRESET", "Use a preset"),
    a(
        Effects,
        "wave ATTRIBUTE PERCENT",
        "Wave between the value now and another",
    ),
    a(Effects, "chase ATTRIBUTE PERCENT", "Chase"),
    a(Effects, "step ATTRIBUTE PERCENT", "Step"),
    a(Effects, "ramp ATTRIBUTE PERCENT", "Ramp"),
    a(Effects, "circle PERCENT", "Circle"),
    a(
        Effects,
        "steps ATTRIBUTE PERCENT PERCENT",
        "Go through values in turn",
    ),
    a(
        Effects,
        "smooth [ATTRIBUTE] PERCENT",
        "Glide from step to step",
    ),
    a(Effects, "speed [ATTRIBUTE] BPM", "Speed of the effects"),
    a(
        Effects,
        "speed [ATTRIBUTE] by NAME|off",
        "Let a variable set the speed of effects",
    ),
    a(
        Effects,
        "size [ATTRIBUTE] by NAME|off",
        "Let a variable set the size of effects",
    ),
    a(
        Effects,
        "follow ATTRIBUTE PERCENT NAME",
        "Go towards a value as far as a variable says",
    ),
    a(
        Effects,
        "follow [ATTRIBUTE] by NAME",
        "Let another variable say how far a follow goes",
    ),
    a(
        Effects,
        "beats [ATTRIBUTE] NUMBER [on NUMBER]",
        "Beats for a cycle of the effects",
    ),
    a(
        Effects,
        "spread [ATTRIBUTE] PERCENT",
        "Spread the effects over the units",
    ),
    a(
        Effects,
        "spread [ATTRIBUTE] PERCENT along x|y|z",
        "Spread the effects by where units hang",
    ),
    a(
        Effects,
        "spread [ATTRIBUTE] PERCENT from X Y Z",
        "Spread the effects by the distance from a point",
    ),
    a(Effects, "stop [ATTRIBUTE]", "Stop the effects on the units"),
    a(
        Effects,
        "effect NUMBER",
        "Put an effect of the library on the units",
    ),
    a(
        Effects,
        "effect size PERCENT",
        "Size of the library effects on the units",
    ),
    a(
        Effects,
        "effect rate PERCENT",
        "Rate of the library effects on the units",
    ),
    a(
        Effects,
        "effect off",
        "End the library effects on the units",
    ),
    a(
        Effects,
        "effect FREE new step|absolute|linear|random [ATTRIBUTES]",
        "Make an effect",
    ),
    a(
        Effects,
        "effect FREE new focus|colour",
        "Make an effect of movement or colour",
    ),
    a(
        Effects,
        "effect NUMBER set time SECONDS",
        "Time of a cycle of an effect",
    ),
    a(
        Effects,
        "effect NUMBER set beats NUMBER",
        "Beats for a cycle of an effect",
    ),
    a(
        Effects,
        "effect NUMBER set master NUMBER",
        "Speed master of an effect",
    ),
    a(
        Effects,
        "effect NUMBER set order forward|reverse|bounce|random",
        "Order of an effect",
    ),
    a(
        Effects,
        "effect NUMBER set run on|SECONDS",
        "How long an effect runs",
    ),
    a(
        Effects,
        "effect NUMBER set run NUMBER cycles",
        "How many cycles an effect runs",
    ),
    a(
        Effects,
        "effect NUMBER set seed NUMBER|new",
        "Seed of an effect",
    ),
    a(
        Effects,
        "effect NUMBER set grouping spread|NUMBER",
        "Groups of an effect",
    ),
    a(
        Effects,
        "effect NUMBER set trail even|PERCENT|solo",
        "Trail of an effect",
    ),
    a(
        Effects,
        "effect NUMBER set shape sine|triangle|square|saw-up|saw-down",
        "Shape of an effect",
    ),
    a(
        Effects,
        "effect NUMBER set shape circle|figure-eight|square|line",
        "Shape of an effect",
    ),
    a(
        Effects,
        "effect NUMBER shape POINTS",
        "Draw the shape of an effect",
    ),
    a(
        Effects,
        "effect NUMBER set scale PERCENT",
        "How far an effect moves",
    ),
    a(
        Effects,
        "effect NUMBER set scale ATTRIBUTE PERCENT",
        "How far an effect moves",
    ),
    a(
        Effects,
        "effect NUMBER add ATTRIBUTE",
        "Add a channel to a random effect",
    ),
    a(
        Effects,
        "effect NUMBER remove ATTRIBUTE",
        "Remove a channel of a random effect",
    ),
    a(
        Effects,
        "effect NUMBER set build on|off",
        "Whether units stay on in a step effect",
    ),
    a(
        Effects,
        "effect NUMBER set negative on|off",
        "Turn the states of a step effect round",
    ),
    a(
        Effects,
        "effect NUMBER set ATTRIBUTE speed BPM",
        "Speed in a random effect",
    ),
    a(
        Effects,
        "effect NUMBER set ATTRIBUTE speed variance PERCENT",
        "Speed variance in a random effect",
    ),
    a(
        Effects,
        "effect NUMBER set ATTRIBUTE beats NUMBER",
        "Beats in a random effect",
    ),
    a(
        Effects,
        "effect NUMBER set ATTRIBUTE master NUMBER",
        "Speed master in a random effect",
    ),
    a(
        Effects,
        "effect NUMBER set ATTRIBUTE phase DEGREES",
        "Phase in a random effect",
    ),
    a(
        Effects,
        "effect NUMBER set ATTRIBUTE phase variance PERCENT",
        "Phase variance in a random effect",
    ),
    a(
        Effects,
        "effect NUMBER set ATTRIBUTE low PERCENT",
        "Low level in a random effect",
    ),
    a(
        Effects,
        "effect NUMBER set ATTRIBUTE low variance PERCENT",
        "Low variance in a random effect",
    ),
    a(
        Effects,
        "effect NUMBER set ATTRIBUTE high PERCENT",
        "High level in a random effect",
    ),
    a(
        Effects,
        "effect NUMBER set ATTRIBUTE high variance PERCENT",
        "High variance in a random effect",
    ),
    a(
        Effects,
        "effect NUMBER set ATTRIBUTE ratio PERCENT",
        "Ratio in a random effect",
    ),
    a(
        Effects,
        "effect NUMBER set ATTRIBUTE ratio variance PERCENT",
        "Ratio variance in a random effect",
    ),
    a(
        Effects,
        "effect NUMBER set ATTRIBUTE attack PERCENT",
        "Attack in a random effect",
    ),
    a(
        Effects,
        "effect NUMBER set ATTRIBUTE decay PERCENT",
        "Decay in a random effect",
    ),
    a(
        Effects,
        "effect NUMBER action NUMBER ATTRIBUTE PERCENT",
        "Level in an action of an effect",
    ),
    a(
        Effects,
        "effect NUMBER action NUMBER ATTRIBUTE background [AMOUNT]",
        "Background level in an action of an effect",
    ),
    a(
        Effects,
        "effect NUMBER action NUMBER preset PRESET",
        "Preset in an action of an effect",
    ),
    a(
        Effects,
        "effect NUMBER action NUMBER time|dwell|step SECONDS",
        "Times of an action of an effect",
    ),
    a(
        Effects,
        "effect NUMBER action NUMBER take",
        "Take the programmer into an action of an effect",
    ),
    a(
        Effects,
        "effect NUMBER action NUMBER insert",
        "Insert an action into an effect",
    ),
    a(
        Effects,
        "effect NUMBER action NUMBER delete",
        "Delete an action of an effect",
    ),
    a(
        Effects,
        "effect NUMBER step NUMBER units",
        "Units of a step of an effect",
    ),
    a(
        Effects,
        "effect NUMBER step NUMBER on|off ATTRIBUTE PERCENT",
        "Level in a step of an effect",
    ),
    a(
        Effects,
        "effect NUMBER step NUMBER on|off ATTRIBUTE background [AMOUNT]",
        "Background level in a step of an effect",
    ),
    a(
        Effects,
        "effect NUMBER step NUMBER on|off preset PRESET",
        "Preset in a step of an effect",
    ),
    a(
        Effects,
        "effect NUMBER step NUMBER step|in|dwell|decay SECONDS",
        "Times of a step of an effect",
    ),
    a(
        Effects,
        "effect NUMBER step NUMBER insert",
        "Insert a step into an effect",
    ),
    a(
        Effects,
        "effect NUMBER step NUMBER delete",
        "Delete a step of an effect",
    ),
    a(
        Effects,
        "random ATTRIBUTE PERCENT PERCENT",
        "Make a random effect and put it on the units",
    ),
    a(
        Effects,
        "variable NAME PERCENT",
        "Make a variable, or set its level",
    ),
    a(
        Effects,
        "variable NAME new",
        "Make a variable that is not there",
    ),
    a(
        Effects,
        "variable NAME = EXPRESSION",
        "Calculate a variable from others",
    ),
    a(Effects, "variable NAME off", "Remove a variable"),
    a(Effects, "tap", "Tap the tempo"),
    a(Effects, "one", "This is the first beat"),
    a(Effects, "tempo BPM", "Tempo"),
    a(Effects, "speedmaster NUMBER BPM", "Tempo of a speed master"),
    a(Effects, "speedmaster NUMBER tap", "Tap a speed master"),
    a(
        Effects,
        "speedmaster NUMBER one",
        "This is the first beat of a speed master",
    ),
    a(
        Effects,
        "speedmaster NUMBER name [NAME]",
        "Name a speed master",
    ),
    a(
        Effects,
        "speedmaster NUMBER sync hand|midi|link|sound",
        "What a speed master follows",
    ),
    a(Cues, "store CUE", "Store a cue"),
    a(
        Cues,
        "time CUE delay SECONDS",
        "Change only the delay of a cue",
    ),
    a(Cues, "update", "Update the cue that the light comes from"),
    a(
        Cues,
        "update preset",
        "Update the presets that the current cue has its values from",
    ),
    a(
        Cues,
        "store CUE only",
        "Store a cue, and leave those after it as they are",
    ),
    a(
        Cues,
        "store CUE to CUE",
        "Store a cue, and let it go on to another at most",
    ),
    a(
        Cues,
        "tracking on|off [LIST]",
        "Whether changes in a cue go on to those after it",
    ),
    a(
        Cues,
        "block CUE",
        "Let nothing from before go on into a cue",
    ),
    a(
        Cues,
        "block CUE PART [for UNITS]",
        "Let a cue itself set what goes on into it",
    ),
    a(
        Cues,
        "unblock CUE [PART] [for UNITS]",
        "Take out of a cue what is the same before it",
    ),
    a(
        Cues,
        "assert CUE on|off",
        "Start what goes on into a cue as if the cue set it",
    ),
    a(
        Cues,
        "in CUE [thru CUE] ATTRIBUTE PERCENT [for UNITS]",
        "Change a value in a cue",
    ),
    a(
        Cues,
        "in CUE [thru CUE] ATTRIBUTE by AMOUNT [for UNITS]",
        "Change a value in a cue from what it has there",
    ),
    a(
        Cues,
        "in CUE [thru CUE] ATTRIBUTE off [for UNITS]",
        "Let a value in a cue be as in the cue before",
    ),
    a(
        Cues,
        "in CUE [thru CUE] ATTRIBUTE release [for UNITS]",
        "Let go of a value in a cue",
    ),
    a(Cues, "list LIST", "Work with another cue list"),
    a(Cues, "list NUMBER NAME", "Make a cue list, or name it"),
    a(Cues, "time CUE UP [DOWN [DELAY]]", "Fade times of a cue"),
    a(Cues, "time CUE PART UP|off", "Own time for a part of a cue"),
    a(
        Cues,
        "cuepart CUE NUMBER [ATTRIBUTE] for UNITS",
        "Put values of a cue in a numbered part",
    ),
    a(
        Cues,
        "cuepart CUE NUMBER time UP [DOWN [DELAY]]",
        "Fade times of a numbered part of a cue",
    ),
    a(
        Cues,
        "cuepart CUE NUMBER off",
        "Remove a numbered part of a cue",
    ),
    a(
        Cues,
        "follow CUE SECONDS|off",
        "Start the next cue by itself",
    ),
    a(
        Cues,
        "hang CUE SECONDS|off",
        "Start the next cue by itself, timed from when the fades are complete",
    ),
    a(
        Cues,
        "shift CUE SECONDS [reverse|middle|ends]",
        "Start the units one after another",
    ),
    a(Cues, "shift CUE off", "Start the units together"),
    a(Cues, "mib CUE on|off", "Move in black before a cue"),
    a(Cues, "mib all on|off", "Move in black for all cues"),
    a(Cues, "tempo CUE BPM|off", "Tempo when a cue starts"),
    a(
        Cues,
        "priority LEVEL [LIST]",
        "Priority of a cue list, 1 to 9",
    ),
    a(
        Cues,
        "priority LEVEL|off LIST PART",
        "Another priority for a part of the values",
    ),
    a(
        Cues,
        "feature NAME ATTRIBUTES",
        "Make a feature group, a part of the values with a name",
    ),
    a(Cues, "feature NAME off", "Delete a feature group"),
    a(
        Cues,
        "mix latest|highest|lowest|add|subtract|multiply [LIST]",
        "How the dimmers of a cue list mix with other lists",
    ),
    a(
        Cues,
        "mix WAY [LIST]",
        "Mix as a plugin says, such as blends/screen",
    ),
    a(
        Cues,
        "fadein SECONDS|off [LIST]",
        "How long a cue list fades in when it starts",
    ),
    a(
        Cues,
        "fader CURVE|off LIST [PART]",
        "What the fader of a cue list does to a part of the values",
    ),
    a(Cues, "curve NAME POINTS", "Make a curve for faders"),
    a(Cues, "curve NAME off", "Delete a curve"),
    a(
        Cues,
        "release SECONDS|off [LIST]",
        "How long a cue list fades out",
    ),
    a(
        Things,
        "lock cue CUE [LIST]",
        "Keep a cue from being changed by others",
    ),
    a(
        Things,
        "lock list LIST",
        "Keep a cue list from being changed by others",
    ),
    a(
        Things,
        "lock group|preset|effect|macro|snapshot NUMBER",
        "Keep a group, preset, effect, macro or snapshot from being changed by others",
    ),
    a(Things, "unlock cue CUE [LIST]", "Unlock a cue"),
    a(Things, "unlock list LIST", "Unlock a cue list"),
    a(
        Things,
        "unlock group|preset|effect|macro|snapshot NUMBER",
        "Unlock a group, preset, effect, macro or snapshot",
    ),
    a(Things, "submaster [NUMBER] NAME", "Make a master"),
    a(
        Things,
        "holds MASTER PARTS|all",
        "Which values a master holds back",
    ),
    a(
        Things,
        "holds MASTER effects|speed [PARTS]",
        "Make a master for the size or speed of effects",
    ),
    a(
        Things,
        "holds MASTER lists|rate",
        "Make a master for the level of cue lists, or for how fast cues go",
    ),
    a(
        Things,
        "scope MASTER add|remove unit|group|tag WHICH",
        "What a master is over",
    ),
    a(
        Things,
        "scope MASTER add|remove list LIST",
        "Which cue lists a master is over",
    ),
    a(Things, "scope MASTER all", "Let a master be over all"),
    a(
        Things,
        "under MASTER OTHER|off",
        "Put a master under another",
    ),
    a(
        Things,
        "exempt grand|blackout add|remove unit|group|tag WHICH",
        "What the grand master or blackout leaves alone",
    ),
    a(
        Things,
        "exempt grand|blackout none",
        "Let the grand master or blackout be over all",
    ),
    a(Things, "name CUE [NAME]", "Name a cue"),
    a(
        Things,
        "name cue|list|group|preset|macro|master NUMBER NAME",
        "Give another name",
    ),
    a(Things, "renumber CUE FREE", "Give a cue another number"),
    a(
        Things,
        "copy cue CUE [thru CUE] FREE",
        "Copy cues as they look to free numbers",
    ),
    a(
        Things,
        "copy cue CUE [thru CUE] to FREE [LIST]",
        "Copy cues as they look, also to another list",
    ),
    a(
        Things,
        "renumber cue|list|group|preset|macro|master NUMBER FREE",
        "Give another number",
    ),
    a(
        Things,
        "colour cue|list|group|preset|macro|master NUMBER COLOUR|off",
        "Mark with a colour, 1 to 6",
    ),
    a(
        Things,
        "note cue|list|group|preset|macro|master NUMBER [TEXT|off]",
        "Write or read a note",
    ),
    a(
        Things,
        "tag cue|list|group|preset|macro|master NUMBER TAGS",
        "Add tags",
    ),
    a(
        Things,
        "untag cue|list|group|preset|macro|master NUMBER TAGS",
        "Take tags away",
    ),
    a(
        Things,
        "delete cue|list|group|preset|macro|master OLD",
        "Delete",
    ),
    a(Things, "target NAME X Y Z", "Save or move a target"),
    a(
        Things,
        "name target NUMBER NAME",
        "Give a target another name",
    ),
    a(
        Things,
        "renumber target NUMBER FREE",
        "Give a target another number",
    ),
    a(
        Things,
        "colour target NUMBER COLOUR|off",
        "Mark a target with a colour",
    ),
    a(Things, "tag target NUMBER TAGS", "Add tags to a target"),
    a(
        Things,
        "untag target NUMBER TAGS",
        "Take tags from a target",
    ),
    a(Things, "delete target OLD", "Delete a target"),
    a(
        Things,
        "name effect NUMBER NAME",
        "Give an effect another name",
    ),
    a(
        Things,
        "renumber effect NUMBER FREE",
        "Give an effect another number",
    ),
    a(
        Things,
        "colour effect NUMBER COLOUR|off",
        "Mark an effect with a colour",
    ),
    a(
        Things,
        "note effect NUMBER [TEXT|off]",
        "Write or read the note of an effect",
    ),
    a(Things, "tag effect NUMBER TAGS", "Add tags to an effect"),
    a(
        Things,
        "untag effect NUMBER TAGS",
        "Take tags from an effect",
    ),
    a(Things, "copy effect NUMBER [FREE]", "Copy an effect"),
    a(Things, "delete effect OLD", "Delete an effect"),
    a(Things, "restore [DELETED]", "Bring back what was deleted"),
    a(Things, "song add NAME", "Add a song to the setlist"),
    a(Things, "song NUMBER name NAME", "Give a song another name"),
    a(Things, "song NUMBER do COMMAND", "Set what a song does"),
    a(
        Things,
        "song NUMBER move NUMBER",
        "Move a song in the setlist",
    ),
    a(Things, "song NUMBER off", "Take a song out of the setlist"),
    a(Tell, "timecode", "Show the timecode tracks"),
    a(
        Things,
        "timecode NUMBER name [NAME]",
        "Name a timecode track",
    ),
    a(
        Things,
        "timecode NUMBER source mtc NAME",
        "Take MIDI timecode",
    ),
    a(
        Things,
        "timecode NUMBER source ltc NAME",
        "Take LTC from a sound input",
    ),
    a(
        Things,
        "timecode NUMBER source artnet CARD",
        "Take Art-Net timecode",
    ),
    a(Things, "timecode NUMBER source off", "Take no timecode"),
    a(
        Things,
        "timecode NUMBER rate RATE|received",
        "Set the rate of a timecode track",
    ),
    a(
        Things,
        "timecode NUMBER offset OFFSET|off",
        "Set the offset of a timecode track",
    ),
    a(
        Things,
        "timecode NUMBER loss stop",
        "Stop when timecode is lost",
    ),
    a(
        Things,
        "timecode NUMBER loss run SECONDS",
        "Run on when timecode is lost",
    ),
    a(Tell, "timeline", "Show the timelines"),
    a(Tell, "timeline NUMBER", "Show the events of a timeline"),
    a(
        Things,
        "timeline add [FREE] NAME [rate RATE]",
        "Add a timeline",
    ),
    a(
        Things,
        "timeline NUMBER at TIME do COMMAND",
        "Add an event to a timeline",
    ),
    a(
        Things,
        "timeline NUMBER event EVENT off",
        "Remove an event from a timeline",
    ),
    a(
        Things,
        "timeline NUMBER event EVENT at TIME",
        "Move an event in a timeline",
    ),
    a(
        Things,
        "timeline NUMBER event EVENT do COMMAND",
        "Change what an event of a timeline does",
    ),
    a(
        Things,
        "timeline NUMBER event EVENT at TIME do COMMAND",
        "Move an event of a timeline and change what it does",
    ),
    a(
        Things,
        "timeline NUMBER marker at TIME NAME",
        "Add a marker to a timeline",
    ),
    a(
        Things,
        "timeline NUMBER marker MARKER off",
        "Remove a marker from a timeline",
    ),
    a(
        Things,
        "timeline NUMBER marker MARKER at TIME",
        "Move a marker in a timeline",
    ),
    a(
        Things,
        "timeline NUMBER marker MARKER name NAME",
        "Give a marker another name",
    ),
    a(
        Things,
        "timeline NUMBER quantize COUNT frames|seconds|beats",
        "Move the events of a timeline to even steps",
    ),
    a(Things, "timeline NUMBER record", "Record into a timeline"),
    a(
        Things,
        "timeline NUMBER record off",
        "End the recording into a timeline",
    ),
    a(
        Things,
        "timeline NUMBER source clock|TRACK",
        "Choose what a timeline gets its time from",
    ),
    a(
        Things,
        "timeline NUMBER offset OFFSET|off",
        "Set the offset of a timeline",
    ),
    a(
        Things,
        "timeline NUMBER name NAME",
        "Give a timeline another name",
    ),
    a(Things, "delete timeline OLD", "Remove a timeline"),
    a(Play, "timeline NUMBER start", "Start a timeline"),
    a(Play, "timeline NUMBER pause", "Pause a timeline"),
    a(Play, "timeline NUMBER stop", "Stop a timeline"),
    a(
        Play,
        "timeline NUMBER go TIME",
        "Go to a time in a timeline",
    ),
    a(Tell, "calendar", "Show the calendar"),
    a(
        Things,
        "calendar add [FREE] NAME at WHEN do COMMAND",
        "Add a calendar entry",
    ),
    a(
        Things,
        "calendar NUMBER at WHEN",
        "Change when an entry is for",
    ),
    a(
        Things,
        "calendar NUMBER do COMMAND",
        "Change what an entry does",
    ),
    a(
        Things,
        "calendar NUMBER name NAME",
        "Give an entry another name",
    ),
    a(
        Things,
        "calendar NUMBER on|off",
        "Switch an entry on or off",
    ),
    a(
        Things,
        "calendar on|off",
        "Switch the whole calendar on or off",
    ),
    a(
        Things,
        "calendar place LATITUDE LONGITUDE",
        "Say where the sun rises and sets for the calendar",
    ),
    a(
        Things,
        "calendar place off",
        "Forget the place of the calendar",
    ),
    a(Things, "delete calendar OLD", "Remove a calendar entry"),
    a(Tell, "outside", "Show the outside calendar"),
    a(
        Things,
        "outside file FILE|off",
        "Choose the .ics file of the outside calendar",
    ),
    a(
        Things,
        "outside link URL|off",
        "Choose the https link of the outside calendar, or forget it",
    ),
    a(
        Things,
        "outside NAME [skip] do COMMAND",
        "Say what events with a name do",
    ),
    a(
        Things,
        "outside NAME catch up do COMMAND",
        "Say what events with a name do, also when missed",
    ),
    a(
        Things,
        "outside NAME off",
        "Let events with a name do nothing",
    ),
    a(Things, "record", "Record a macro"),
    a(Things, "record off", "Stop recording and keep nothing"),
    a(
        Things,
        "macro [NUMBER] NAME",
        "Save what was recorded as a macro",
    ),
    a(Things, "add MACRO COMMAND", "Add a step to a macro"),
    a(
        Things,
        "insert MACRO STEP COMMAND",
        "Put a step into a macro before another",
    ),
    a(Things, "wait NUMBER [s|beats]", "Wait, in a macro"),
    a(Things, "cut MACRO STEP", "Take a step out of a macro"),
    a(
        Things,
        "snapshot [NUMBER] NAME save",
        "Save what is on as a snapshot",
    ),
    a(Things, "snapshot SNAPSHOT off", "Remove a snapshot"),
    a(
        Things,
        "name snapshot NUMBER NAME",
        "Give a snapshot another name",
    ),
    a(
        Things,
        "renumber snapshot NUMBER FREE",
        "Give a snapshot another number",
    ),
    a(Things, "key KEY COMMAND", "Give a key something to do"),
    a(Things, "key KEY off", "Take away what a key does"),
    a(
        Things,
        "map INPUT variable NAME",
        "Let a fader set a variable",
    ),
    a(
        Things,
        "map INPUT master [NAME]",
        "Let a fader set the grand master or another",
    ),
    a(
        Things,
        "map INPUT level LIST",
        "Let a fader set the level of a cue list",
    ),
    a(
        Things,
        "map INPUT do COMMAND",
        "Give a button something to do",
    ),
    a(
        Things,
        "map INPUT let go COMMAND",
        "What a button does when it is let go",
    ),
    a(Things, "map INPUT off", "Take away what an input does"),
    a(Things, "midi NAME on", "Use a MIDI input"),
    a(Things, "midi NAME off", "Use a MIDI input no more"),
    a(
        Things,
        "midi clock NAME",
        "Take the clock of a MIDI input for the source midi",
    ),
    a(Things, "midi clock off", "Take the clock of no MIDI input"),
    a(
        Things,
        "sound input NAME",
        "Take the beat of a sound input for the source sound",
    ),
    a(Things, "sound input off", "Take the beat of no sound input"),
    a(
        Things,
        "sound follow VARIABLE all|low|high [GAIN]",
        "Set a variable from the level of the sound input",
    ),
    a(Things, "sound follow off", "Follow the sound no more"),
    a(
        Things,
        "sound beat half|double|normal",
        "Take the beat of the sound at half or double its tempo, or as it is",
    ),
    a(Rig, "patch UNITS TYPE ADDRESS", "Patch units"),
    a(Rig, "patch UNITS ADDRESS", "Move units to another address"),
    a(Rig, "unpatch UNITS", "Remove units from the patch"),
    a(Rig, "place UNITS X Y Z", "Set where units hang"),
    a(Rig, "place UNITS off", "Take away where units hang"),
    a(Rig, "turn UNITS RX RY RZ", "Set how units are turned"),
    a(Rig, "family TYPE NAME", "Put a type of lamp in a family"),
    a(
        Rig,
        "family TYPE off",
        "Let a type of lamp belong to no family",
    ),
    a(Rig, "output UNIVERSES sacn", "Send as sACN multicast"),
    a(
        Rig,
        "output UNIVERSES sacn|artnet IP [UNIVERSE]",
        "Send to one receiver",
    ),
    a(
        Rig,
        "output UNIVERSES add sacn|artnet IP [UNIVERSE]",
        "Send to one more receiver",
    ),
    a(
        Rig,
        "output UNIVERSES off|default",
        "Do not send, or send as the others",
    ),
    a(File, "save [FILE]", "Save the show"),
    a(File, "open FILE", "Open a show"),
    a(File, "open! FILE", "Open a show without saving this one"),
    a(File, "new [with lamps] FILE", "Make a new show"),
    a(
        File,
        "new! [with lamps] FILE",
        "Make a new show without saving this one",
    ),
    a(
        File,
        "earlier VERSION FILE",
        "Open a copy of an earlier version",
    ),
    a(
        File,
        "earlier! VERSION FILE",
        "Open an earlier version without saving",
    ),
    a(
        File,
        "plugin PLUGIN on|off|remove",
        "Turn a plugin on or off",
    ),
    a(
        File,
        "plugin PLUGIN play|values|master|look",
        "Let in a plugin of your own",
    ),
    a(
        File,
        "app APP look|play|change",
        "Let another program or AI in",
    ),
    a(File, "app APP key", "Give a program a new key"),
    a(File, "app APP remove", "Let a program in no more"),
    a(File, "app all on|off", "Turn all other programs on or off"),
    a(File, "users", "The users"),
    a(File, "user add NAME look|play|change", "Add a user"),
    a(File, "user remove NAME", "Take a user away"),
    a(File, "user NAME units GROUP|all", "Limit a user to groups"),
    a(
        File,
        "user NAME attributes FAMILY|all",
        "Limit a user to families of attributes",
    ),
    a(
        File,
        "user NAME lists LIST|all",
        "Limit a user to cue lists",
    ),
    a(File, "osc", "Whether OSC is listened for"),
    a(File, "osc on PORT [network]", "Listen for OSC"),
    a(File, "osc off", "Listen for OSC no more"),
    a(File, "q", "Quit"),
    a(File, "q!", "Quit without saving"),
    a(Tell, "help [WORD]", "What can be done"),
    a(Tell, "s", "What the cue list does now"),
    a(Tell, "why UNIT [ATTRIBUTE]", "Why a unit looks as it does"),
    a(Tell, "list", "The cues"),
    a(Tell, "lists", "The cue lists"),
    a(Tell, "groups", "The groups"),
    a(Tell, "masters", "The masters and what they are over"),
    a(Tell, "mixes", "The ways to mix cue lists"),
    a(Tell, "curves", "The curves for faders"),
    a(Tell, "features", "The feature groups and what is in them"),
    a(Tell, "presets", "The presets"),
    a(Tell, "effects", "The effects"),
    a(Tell, "attributes", "The names of what units can do"),
    a(Tell, "tags [TAG]", "What has which tag"),
    a(
        Tell,
        "uses cue|group|preset|effect|macro NUMBER",
        "Where it is used",
    ),
    a(Tell, "programmers", "The programmers and what they hold"),
    a(Tell, "macros", "The macros and their steps"),
    a(Tell, "keys", "What the keys do"),
    a(Tell, "history", "What was changed, when and by whom"),
    a(Tell, "deleted", "What can be brought back"),
    a(Tell, "patch", "The patch"),
    a(Tell, "types", "The types of units"),
    a(Tell, "families", "The types of lamps that are in a family"),
    a(Tell, "output", "Where the universes go"),
    a(Tell, "earlier", "The versions before the last saves"),
    a(Tell, "plugins", "The plugins"),
    a(Tell, "midi", "The MIDI inputs, and which are used"),
    a(Tell, "gels book NAME", "Look at a gel book"),
    a(Tell, "gels find [TEXT]", "Search the filters of the book"),
    a(Tell, "gels sort number|hue|name", "Sort the filters"),
    a(
        Tell,
        "gels choose NUMBER",
        "Choose a filter, which changes no light",
    ),
    a(Tell, "sound", "The sound inputs, and which is used"),
    a(Tell, "apps", "Other programs that are let in"),
];

/// More about some of the words.
const MORE: &[(&str, &str)] = &[
    ("home", "home also stops effects on the selected units. Offsets stay: offset off takes them away"),
    ("timecode", "a show has ten timecode tracks, and timecode lists them with where they are: none, locked, running on, stopped (the source stands still) or lost. timecode NUMBER name NAME names one, and without NAME takes the name away. source mtc NAME takes MIDI timecode from a MIDI input, source ltc NAME takes LTC from a sound input, from its channel 1, or another with source ltc NAME channel 2, source artnet CARD takes Art-Net timecode on the network card with that IPv4 address, stream 0 from any sender, or with stream NUMBER and then from ADDRESS, such as source artnet 10.0.0.2 stream 1 from 10.0.0.5, and source off none. While two send the same stream, the first is followed until it is quiet for a second. On macOS only one card at a time may be heard. rate is 23.976, 24, 25, 29.97, 29.97df or 30, and a source at another rate is not followed, or received to follow any. offset is added to the position, such as timecode 2 offset -00:00:10:00. loss stop holds the track when timecode is lost, and loss run 5 first goes on for up to 5 seconds. Only you can choose a source: not a user on the network, macro, song, key, input, plugin or other program. MIDI timecode is read, on each input of its own, quarter frames forwards and backwards and full frames, which put the track there at once. It has no 23.976 and no 29.97 without drop frame: a sender at those says 24 or 30. LTC is read too, and sound tells what is wrong with an LTC input. Art-Net timecode is read on UDP port 6454, at 24, 25, 29.97df or 30, and timecode says what is wrong with it, such as a port that another program has. Nothing is sent, so a sender has to send to this computer or broadcast"),
    ("outside", "an .ics file in the folder of the show, such as one from another calendar. FILE is only its name, such as events.ics, and only the person at the computer can choose it, not a user on the network or another program. outside lists the names of the events in it. At the start of an event with a NAME that has a command, the command is run, for example outside Doors open do run Evening or outside Curtain catch up do c 5. Names without a command do nothing, and the text of the file is never run. A name can be put in double quotes, which is needed if it has do, off, skip or catch as a word, or has file or link as its first word. The show keeps the names and commands, not the events. Instead of a file, outside link URL gives an https link, and outside link off forgets it. It is typed by itself in the terminal of this computer, or given in the field for it of the Calendar part on the page of this computer, never as a command there. The link is a secret: it is kept beside the users of this computer in a file that only you can read, not in the show, so type it again on another computer, such as a backup. Until then the last copy on that computer is used, if it has one, and it says that the link is missing. The link is read every 5 minutes, within 30 seconds and 8 MiB, and a redirect only to https. While it cannot be read the last good copy is used, also after a restart. A file is read again when it changes, and the last good copy of it is used while it cannot be read, until the program ends. Events run as calendar entries, also with skip, which is usual, and catch up, and calendar off stops them too"),
    ("timeline", "a timeline runs commands at times, on Lumora's clock or on a timecode track, see timecode. timeline add Song rate 25 makes one, at 23.976, 24, 25, 29.97, 29.97df or 30, and 30 without rate. TIME is timecode at its rate, such as 00:01:30:00, or 00:01:30;00 for 29.97df. timeline 1 at 00:00:10:00 do c 5 adds an event, timeline 1 lists them with their numbers, and timeline 1 event 2 off removes one, and timeline 1 event 2 at 00:00:12:00 moves it, and timeline 1 event 2 do g 1 changes what it does, and timeline 1 event 2 at 00:00:12:00 do g 1 both. While it records, the number of an event is that of the list without what is being recorded. A marker is a name at a time, and does nothing: timeline 1 marker at 00:01:00:00 Chorus adds one, timeline 1 lists them with numbers of their own, and timeline 1 marker 1 name Verse, timeline 1 marker 1 at 00:01:02:00 and timeline 1 marker 1 off change and remove one. timeline 1 record starts it and keeps each go, back, go to a cue, release and snapshot recall that a person does, as an event at the time it has then: typed, from the page, keys, MIDI, OSC, or a user on the network. A macro or song counts when a person runs it, up to its first wait. The calendar, timelines, programs and plugins do not count, nor what is refused. The events are put in when the recording ends, so none of them runs in that pass, and one undo takes them all back. It ends by timeline 1 record off, pause or stop, by a save, open, new, quit, undo or change of a timeline, when this computer no longer has the light, and at 1000 events. timeline 1 quantize 1 beats moves each event to the nearest beat from time 0, at the tempo of speed master 1, or of another with timeline 1 quantize 1 beats speedmaster 2. 0.5 beats is half a beat. timeline 1 quantize 1 seconds and timeline 1 quantize 5 frames do the same with seconds and frames. These seconds are real seconds: at 23.976, 29.97 and 29.97df the times drift from whole seconds of the timecode. On a timecode track, record needs a position from the track, and nothing is kept while it has none or timecode is lost. An event can do what a calendar entry can, but not start with timeline. timeline 1 source 3 follows timecode track 3, and source clock Lumora's own clock, which is usual. offset is added to the time of a track, such as timeline 1 offset -00:00:10:00. timeline 1 start starts it, pause holds it, start goes on, and stop puts it back at the start. timeline 1 go 00:01:00:00 goes to a time, also when it is paused or stopped. Each event runs once as its time passes. After a jump, by go or by the timecode, the cue lists are set as if it had played there from the start, by its c, g, b, r and level events: macros, snapshots and all else on the way are not run, and Lumora says what was left out. More than two seconds forwards or a quarter of a second back is a jump. A timeline on a track starts and pauses and stops like the others, but goes where the track is. When timecode is lost it waits, after running on if the track is set to. Timelines run on the computer that has the light, and are stopped when Lumora starts or another show is opened. A backup that takes over starts those that the main computer played and that follow a track, from where its own timecode is, without setting the cue lists. It says which of those on the clock it does not start, and if it does not know what was played it starts none. Only you and users on the network who may change can make and change timelines: not a macro, song, key, input, plugin or other program. An event, and a macro that it runs, cannot do more than a calendar entry. delete timeline takes a number or a name, and restore brings it back"),
    ("calendar", "an entry runs a command at a time. WHEN is at TIME|sunrise|sunset [OFFSET] once DATE|daily|weekdays DAY,DAY|weekly DAY|monthly 1-31|yearly MM-DD [until DATE] [skip|catch up], for example calendar add House open at 18:00 weekdays friday,saturday until 2027-08-31 do c 5, or calendar add Dusk at sunset -30m daily catch up do run Evening. TIME is as 18:00 or 18:00:30, DATE as 2027-08-31, OFFSET as -30m or +1h30m and at most 12 hours, and a day is monday or mon. skip, which is usual, leaves out a time that passed while nothing ran, and catch up does not. NUMBER is that of the entry, which calendar lists. The things in a command can get another number or name. A command cannot start with song or calendar, and what a song cannot do an entry cannot either. LATITUDE is -90 to 90 with north positive, LONGITUDE -180 to 180 with east positive, for example calendar place 55.68 12.57. delete calendar takes a number or a name, and restore brings it back. Only you and users on the network who may change can change the calendar: not a macro, song, key, input, plugin or other program. Entries run on the computer that has the light, each once for each time, as the command of a song but with nothing selected, and a macro that one runs cannot do more than an entry. The calendar cannot undo, redo, restore, lock or unlock, is kept from what the computer's own person holds, and stops its waiting macros without the light. A time noticed more than a minute late was missed, and of missed times for the same thing only the latest can be caught up"),
    ("network", "network 1 off stops the sending on the first network card (--interface) and network 2 off on the second (--second), to try before a show that the other one does it alone. network 1 on starts it again, and so does a restart. It is refused if the other one does not work, and it is on again by itself if the other one fails. This tries Lumora, not the cables: to try those, unplug one. Only the person at the computer can"),
    ("networks", "for each network its address, whether it sends, its last problem and whether a backup is heard on it. It also says that you have seen what failed"),
    ("lock", "what you change is yours until 30 seconds after your last change of it, and others cannot change it, also not by undo. lock keeps it until unlock, or until you have been away for a minute. A cue list covers its cues. A name can stand for NUMBER. A macro or song leaves out a change that a lock refuses, says so, and does the rest. The person at the computer can take back with undo what a program did, unless the program has locked it. Nothing keeps anything from being played, and no lock is in the show or lasts over a restart"),
    ("unlock", "opens what you have. The person at the computer can also open what others have"),
    ("f", "for example f 1 thru 12, f 1 5 9, f Front, f group 2, or f 25.1 thru 25.4 for cells. With more than one unit selected, next and last select them one at a time, and select all of them selects them all again. Else they go through all units"),
    ("sort", "from the lowest x, y or z to the highest, and with down the other way. Those at the same place keep their order, and units without a place come last. A cell hangs where its unit does. FIRST thru LAST and effects that are started after it follow the new order. A running effect takes it with spread"),
    ("select", "the units whose beam meets the floor, z = 0, at most RADIUS metres from X Y, in place of the selection and in unit order. The beam is taken from what is sent now, with effects and offsets. A unit without pan and tilt points down as it is turned. Units without a place, with pan or tilt that are not in degrees, under the floor or with a beam that does not go down are not selected. X and Y are metres, from -1000 to 1000, and RADIUS from 0 to 1000. How bright a unit is does not matter"),
    ("why", "what sets each value, what it covers, and what is sent. The one that wins comes first"),
    ("preset", "as says which layer the new values go into: selective keeps one for each unit, global one for the type of each unit, family one for its family, or its type if it has none, and universal one for all units. Without as it is the type of the last save, which is family for a new preset and universal for an old one with a value for all units. The saved units lose narrower values of what is saved, and where they differ, the unit with the lowest number gives the shared value and the others keep their own. Pan and tilt are kept for each unit"),
    ("update", "each value set by hand goes into the cue that the current cue has it from, which is the current one or one before it. What no cue up to there has stays in the programmer. In a list with tracking off, the cues after the current one stay as they are. With preset, each value that the current cue has from a preset goes into that preset, into the layer that it comes from: the unit's own, its type, its family or universal. All cues that are linked to it follow. A preset from before layers that has one value for all units gives all of them the new one, and keeps a value for each unit if there are two. Other values are left"),
    ("store", "it takes the values set by hand. only, track or to CUE at the end says how far the change goes on"),
    ("in", "changes the cue without what is set by hand. It takes the selected units if there is no for. PERCENT can be 40 thru 60, 45deg or dmx 128 too. AMOUNT can be 10, -5%, 10deg or -10 thru 10. only, track or to CUE before for says how far it goes on, and with by it can be at the end too. thru changes all cues from the first to the second: a value or release is set in the first and goes on through the others, off takes it out of each, by changes what each has, and to CUE is for one cue"),
    ("time", "a part is dimmer, position, colour, beam or an attribute. It can have UP DOWN DELAY too"),
    ("cuepart", "NUMBER is 1 to 99. It takes the values that the cue sets for the units, all or those of dimmer, position, colour, beam, an attribute or a feature group. A new part has the time of the cue. off leaves the values in the cue, and they go by its time again"),
    ("shift", "the last unit starts SECONDS after the first. dimmer, position and so on can come before SECONDS"),
    ("hang", "SECONDS count from when the fades of the cue are complete, and before that if negative. It takes the place of a follow"),
    ("mib", "lamps that are dark before the cue move to their place in it"),
    ("patch", "for example patch 25 thru 30 TYPE 4.1 for universe 4, address 1. A type with two start addresses needs both, such as 4.1 5.1"),
    ("place", "X, Y and Z are metres, from -1000 to 1000, and each can be FIRST thru LAST, spread over the units in their order, for example place 1 thru 4 -3 thru 3 0 6. The angles stay. off takes away both"),
    ("gel", "for example gel Examples EX1. BOOK is a gel book in colour/books beside the show, such as a copy of gels/examples.json, and NUMBER that of a filter with a curve. The books and data are read at the start, when a show in another folder is opened and after a GDTF import that stored data. Each type of the selected units gets its own mix of its emitters, from its data in colour/lamps or else an estimate, and the reply then says estimate. Only its emitters are set, and others that give light are set dark, also in all cells. Cells with other emitters get a mix of their own, and one that cannot mix colours is set dark. A lamp with cyan, magenta and yellow flags (inks, not inverted) and no emitters that can mix is guessed: the light is taken as a 6500 K source, each flag as one that takes away its part, and the levels are those whose colour is nearest, each colour taken relative to the white of its source, so a clear filter leaves the flags open. The reply says estimate, and its score is N/A, as its spectrum is not known. The lowest score is that of the other lamps. The fader does nothing for lamps with flags, also with a saved mix. Its whites, wheels and CTO are not moved. A lamp with emitters that can mix uses them, and its flags are not moved. Units that cannot mix colours are skipped. check says the same and changes nothing. gel blend PERCENT works out the applied filter again with the fader there, from 0 for the most light to 100 for the spectrum most like the filter; gel itself is at 50. It works until there is a new selection, also of the same units, or what gel set, or the patch, has changed, or after undo or redo, or a cue has taken what it set. In a macro that has waited it moves only a filter that the macro applied. A book named blend goes first for its own filter numbers. A drag of a fader is one undo step. save keeps the colour channels of the selected lamps, emitters and cyan, magenta and yellow, in a book of your own, for each lamp type with where the fader was. They are what is set by hand, and else what is on now, as capture takes them. NUMBER starts with a digit. BOOK is the longest name of a book that the words start with before such a word, or else all before the first word that starts with a digit. A book of your own has \"own\": true in its file; no other book is written. Only the types in the selection change, and two lamps of one type with different values are refused. gel then sets the saved mix for those types, and gel blend away from the saved position goes back to the calculated one. A saved filter without a curve works only for the saved types. Only the person at the computer can save, not a macro, key, input, song, program or user. A book whose name starts with save and a space is said with a capital, Save. import puts a transmission curve from a CSV file, with the header wavelength (nm),transmission (0-1) or transmission (%), in a book of your own, which is made if it is not there. A book, file or name with spaces is put in double quotes, such as gel import \"My Book\" 1 \"my files/red.csv\" Deep red. gel import! replaces a filter that is there. A path is only typed in the terminal; in the page the Gels part has a button. A book whose name starts with import and a space is said with a capital"),
    ("emitter", "for example emitter import generic-rgbw red red.csv measured. TYPE is a lamp type as patch names it and ATTRIBUTE one of its emitters; red, green and blue also name those that are kept as inverted cyan, magenta and yellow. A type or file with spaces is put in double quotes. The CSV file has the header wavelength (nm),power (W/sr/nm), or power (W/nm) or power (relative). All emitters of one lamp type have the same unit, so that they can be compared, and nothing is scaled. The file and the date are kept as the source. The data is in colour/lamps beside the show and is used at once. emitter import! replaces what is there. Only the person at the computer can import: a path is typed in the terminal, and in the page the Raw part has a button. emitter TYPE says which emitters have data, how good it is and what is missing"),
    ("gels", "for the Gels part: what you look at in the gel books of colour/books beside the show, and the filter that you choose there. Each user and program has their own, it is not in the show and no light changes. The colours on the screen are what a filter lets through of 3200 K light, scaled so that a clear filter is white, so they are only a guide"),
    ("capture", "every attribute of the selected units and cells goes into the programmer as it is now, without effects, offsets, the grand master and other masters, though the level of a cue list is part of what is caught: the value set by hand unless a cue has taken it, else what is on now, else the default of the type. Nothing is stopped or released"),
    ("aim", "X, Y and Z are metres, from -1000 to 1000, as for place. Pan and tilt go into the programmer, the nearest to what each lamp is doing: its value set by hand unless a cue has taken it, else what is on now, else the default of the type. A unit without a place or without pan and tilt in degrees, or one that cannot reach, is left unchanged and named. NAME is the name or number of a target. The values stay when the target is moved or deleted"),
    ("target", "a point to aim at. The last three words are X, Y and Z, as for aim. Before them NAME is a name, a number, or a number and a name. A target that is there is moved, and a number with another name gives it that name"),
    ("turn", "RX, RY and RZ are degrees, from -360 to 360, and each can be FIRST thru LAST. The place stays, so a unit needs one first"),
    ("family", "for example family TYPE Robe T, with TYPE as types shows it. It is for that type alone, so each mode has its own. What is said here goes before the families known from the start"),
    ("output", "for example output 1 thru 4 sacn, or output all artnet 10.0.0.5. With --second, a receiver can have another address on the second network, as 10.0.0.5,10.1.0.5. UNIVERSE is the number there of the first one, and Art-Net counts from 0"),
    ("release", "off is as cues without a time"),
    ("programmer", "each holds its own values. A paused one keeps them and changes no light. With SECONDS the light fades. The one with the highest priority wins, then the one that is worked in. give puts a copy of the values of PROGRAMMER into the programmer of USER, in place of what it had, and makes one if they have none. One that is paused stays paused. A PROGRAMMER that begins with a number is that number, and all after it is USER. With a name, it must be clear where it ends and the name of the user begins, else use the number. It cannot be kept for later, so not in a macro, key, button, song or map, and other programs cannot do it"),
    ("highlight", "as on other desks. It is laid over the light only: the show does not change, there is no undo step, and the grand master still works on it, as does a blackout. It follows your selection, so next and last show one unit at a time. Open and white are the shutter and colour wheel at the default of the lamp type, the colour flags out and the white emitters full. It is gone after highlight off, after a restart, and for a user on the network who has not asked for anything for a minute. A program, the calendar and a timeline cannot turn it or remdim on or off. A key or other input does it for the person at the computer"),
    ("remdim", "takes the units that nobody with highlight or remdim on has selected to 0, as highlight is laid over the light. With nothing selected it does nothing. A user with limits takes down only their own units"),
    ("freeze", "as on grandMA3. Without it, a cue that sets the same as you takes it from the programmer"),
    ("priority", "a list with a higher one wins, 5 is normal. PART is dimmer, position, colour, beam, an attribute or a feature group"),
    ("feature", "for example feature gobos gobo_wheel_1. It can then have a priority in a list, and a time or shift in a cue"),
    ("mix", "a list that mixes lies over all others with the same priority. highest is HTP and latest is LTP. multiply with a dimmer at 50 halves the others"),
    ("tracking", "with off, store and in change that cue alone. only, track or to CUE after them is for one time"),
    ("block", "a part is dimmer, position, colour, beam, an attribute or all. Changes in the cues before stop there"),
    ("unblock", "the light is the same after it"),
    ("assert", "it gets the times of this cue, and goes over what other lists have taken"),
    ("fadein", "goes for all that the first cue sets, in place of its times and shifts. off is as the cue says"),
    ("fader", "PART is the dimmer if left out. A part with a curve fades in over what is under it. CURVE is linear, slow, fast, smooth, full or one of your own, and full stays whatever the fader does"),
    ("curve", "points as fader and value in percent, for example curve late 0 0 50 0 100 100"),
    ("variable", "a level with a name, for example variable size 50. A new one starts there. Setting it again is not an undo step and is not saved: a show keeps the name and the number, and each starts at 100. A show can make 64, and a number is not used again. What still refers to a removed one takes it as 100. variable NAME = EXPRESSION, with spaces around =, calculates it from others, and it cannot be set by hand. The expression has numbers in percent, names of variables, + - * /, parentheses, min(a, b), max(a, b), abs(a) and sqrt(a), for example variable dim = min(wash, 2 * side) + 10. A variable at 50 is the number 50, the result is kept in 0 to 100, and dividing by 0 gives 0. A name with one of + - * / ( ) , = in it cannot be read there. One that others are calculated from cannot be removed"),
    ("beats", "a cycle takes that many beats of the tempo. on NUMBER lets the effects follow that speed master, and without it they stay with the one they have. keep on NUMBER in place of the beats moves only the effects that go by beats, and each keeps its own"),
    ("speedmaster", "there are speed masters 1 to 10, each with a tempo and beat of its own, and tempo, tap and one are for number 1. One that follows midi, link or sound takes no tempo or taps by hand. The show keeps the name, the tempo and what each follows. name without a NAME takes the name away"),
    ("size", "the size of the effects is multiplied by the level of the variable. off takes that away. It leaves follow as it is"),
    ("speed", "by NAME multiplies the speed by the level of the variable, and off takes that away. An effect that goes by beats keeps the beat, and follow has no speed, so it is left"),
    ("follow", "follow ATTRIBUTE goes from the value underneath towards PERCENT, as far as the level of the variable says, whatever the time. On pan and tilt it is a movement from where the lamp points, as a percent of the range or in degrees. by NAME gives the follows that run another variable, and each keeps its PERCENT"),
    ("spread", "0 is all units together. Without along or from, the units follow the order they are selected in. along x, y or z goes by where they hang, from the lowest to the highest, and from X Y Z by how far they are from that point, in metres from -1000 to 1000. Each starts in proportion: the lowest or nearest first, and the last of n different places PERCENT of a cycle times (n-1)/n behind it. From the lowest up, a place takes all that are at most 1 mm above its first one, and they start together. The next one further on begins a new place, also if it is close to the one before. A cell hangs where its unit does. All selected units need a place"),
    ("effect", "it goes on the selection in its order, for what the effect has and each unit can fade, and takes the place of another effect there. A step effect goes on those that are in its steps, and without a selection on all of them. size is from the light without it to its levels, and rate 100 is as it was made. beats, stop, size by and speed by work on it as on other effects. On the beat the rate does not count, and effect NUMBER again gives it its own time back. spread does not: its Grouping and Trail say how units follow each other. new makes an effect, with a step for each selected unit in a step effect, and set changes one thing of it, also while it runs. A linear effect takes the shapes sine, triangle, square, saw-up and saw-down, and focus and colour take circle, figure-eight, square and line. shape gives a linear, focus or colour effect one of its own: 2 to 64 points as X,Y in percent from -100 to 100, with straight lines between them and back to the first, for example effect 3 shape -100,0 0,100 100,0. In a linear effect X is the time and does not go down. In a random effect each attribute has a speed and levels of its own. action is for an absolute effect and step for a step effect, and their NUMBER can be K thru M for several. A level is as for in, such as 50, 45deg or dmx 128, or background with +10 or -10. Over several, 10 thru 100 is spread evenly and preset 1 thru 3 is repeated until all have one. preset sets what the preset has, and follows it. take puts in what is set by hand, for each unit if they differ. Units without such a value keep the level that was there, and a preset there then becomes its values. Where that level is background, take needs a value on all units. units takes the selection and deals it over the steps in turn. insert makes new ones before the number, each like the one before it, and one past the last adds at the end. SECONDS are seconds, and the cycle is then as long as all of them, except in beats, where the times are parts of the cycle. A cue or programmer has the effect on the units and attributes that it had when it was put on. For an attribute or a unit that is new in the effect, put it on again with effect NUMBER and store"),
    ("steps", "for example steps dimmer 100 0 50, with more values for more steps. It jumps from one to the next. On pan and tilt each value is a movement from where the lamp points, from -100 to 100 percent of the range or in degrees such as 10deg, and 0 is that place itself. Steps of pan and of tilt run together"),
    ("smooth", "the part of each step that is spent gliding there from the one before. 0 jumps and 100 glides all the way. It is for steps"),
    ("key", "for example key F5 g 2, key Space g or key Shift+A f Front. The things in it can get another number or name"),
    ("map", "INPUT is a MIDI or OSC control: cc:CHANNEL:NUMBER, note:CHANNEL:NUMBER or osc:/path, for example map cc:1:7 master or map note:1:36 do g. A button does what plays, selects, sets values or runs effects. let go is for a button that has a do, which stays when do is given again. What a fader is for can get another number or name, and so can the cue lists, cues and snapshots in a command, its groups after f or aim, its presets after use, its effects after effect, its macros after run and its targets after aim. Other names, as in master NAME, halt NAME or those of variables, are kept as they are written"),
    ("midi", "midi lists the MIDI inputs of this computer. midi NAME on uses one and midi NAME off no more, with the name as the list has it, such as midi Launch Control XL on. The show keeps the names, also of inputs that are not plugged in. What a used input sends does what map says for cc: and note:, with the value or the velocity from 0 to 127, so a button presses from 64. midi clock NAME takes the clock of an input, with start, continue, stop and song position, for the speed masters that follow midi, such as after speedmaster 1 sync midi, and midi clock off that of none. The same input can also be used for controls. While one is chosen, the MIDI clock of the page is refused. Only you can choose inputs. There is MIDI on macOS and Windows"),
    ("sound", "sound lists the sound inputs of this computer. sound input NAME takes the beat of one, with the name as the list has it, such as sound input Built-in Microphone, for the speed masters that follow sound, such as after speedmaster 1 sync sound, and sound input off that of none. All channels are mixed, or one is taken with sound input NAME channel 2, so that another can carry LTC. The show keeps the name, also of an input that is not plugged in. While one is chosen, the beat of the sound of the page is refused. sound beat half takes the beat of the sound at half the tempo, sound beat double at twice it, and sound beat normal as it is. That is not saved, as on the page. sound follow VARIABLE all sets a variable from the level of the input, such as sound follow size low 18: all of the sound, the low sound under 200 Hz or the high sound over 2000 Hz, with a gain of 12 dB unless another from 0 to 40 is said. It does so at most 30 times a second, silence gives 0, and so does an input that is off or lost. sound follow off stops and sets it to 0. The show keeps it. A level is no undo step. While it is on, the variable cannot be removed or calculated, what else sets it while an input is chosen is soon overwritten, and Follow the music of the page is refused for it. Without the permission to use the microphone an input may give only silence. Only you can choose it, also the beat and what follows. There is sound on macOS and Windows"),
    ("song", "the songs are in the order of the show, and NUMBER is the place from 1, for example song 2 do c 5 or song 3 move 1. song go, next and back make a song the current one and run its command, if it has one. The things in a command can get another number or name. A command cannot start with song, and a macro cannot change the setlist"),
    ("snapshot", "a snapshot has the cue lists that are on, with their cue and level. snapshot SNAPSHOT takes each to its cue, unless it is there, gives it its level, and releases the other lists. If a list or cue of it is gone, nothing is changed. The programmer, masters, variables and speeds are not touched. When lists share attributes, which one wins can differ from when it was saved. The name cannot end in the word save or off"),
    ("record", "everything that changes the light, the selection or the show is a step. Files and what only tells something are not"),
    ("run", "all steps at once, up to a wait. One undo takes back what it changed. Run it again while it waits, and it starts over"),
    ("add", "for example add 2 g 1, or add 2 wait 4 beats"),
    ("insert", "for example insert 2 1 wait 3 before the first step of macro 2"),
    ("wait", "while a macro is recorded it is a step. The desk can be used while a macro waits"),
    ("delete", "a name works as well as a number"),
    ("app", "APP is a name that you choose, for example app claude change. look sees everything, play runs what is there, and change programs the show"),
    ("user", "for example user add Kim play. The reply has the key of the new user, which is not shown again. look, play and change are as for app. units, attributes and lists limit a user that there is, and all takes that limit away. Groups and lists are said by number or name, with commas between them, such as user Kim units Front, Back wash. The families are dimmer, position, colour and beam. If the words can mean two things, put the name of the user in double quotes. A limit is kept with the user, by the ids of the groups and lists, and the show is not changed. One that the open show does not have gives nothing, never everything. In another show, or after Undo, the same id can be another group or list, which is then the limit. users shows what the limits are in the open show. A request of a user that would change what is outside their limits is refused as a whole"),
    ("osc", "it is off each time Lumora starts, and no show keeps it. osc on PORT, such as osc on 9000, listens for this computer only, and with network on all addresses, so that anyone on the network can work what is mapped. A message does what map says for osc: and its address, and one without a value presses and lets go. At most 200 a second are done, and of a flood the last value. osc off, and osc on with something else, let go of the buttons that are held. Lumora sends nothing back"),
    ("plugin", "what a plugin of your own may do can be more than one of them"),
];

/// More about the actions with this word.
pub fn more(word: &str) -> &'static str {
    let found = MORE.iter().find(|(of, _)| *of == word);
    found.map_or("", |(_, text)| text)
}

/// The action for a command that begins with what units can do.
pub const SET: &str = "Set a value";
pub const HOW: &str = "Find a command with help";

/// Whether there is an action with this first word.
pub fn known(word: &str) -> bool {
    ACTIONS.iter().any(|a| a.word() == word && !is_blank(word))
}

/// All of them, or those with this first word.
pub fn help(word: &str) -> Result<String, String> {
    const WORDS: &str = "Operator words: Fixture UNITS, Group NUMBER, Thru, Plus, Minus, Next, Last; At PERCENT|Full|Out, Intensity PERCENT, Color|Position|Beam PALETTE, Intensity Palette NUMBER, Preset NUMBER, Effect NUMBER; Store Cue CUE [Fade SECONDS] [Delay SECONDS] [only|track], Cue CUE Fade|Delay SECONDS, Store Group NUMBER, Store Palette FAMILY NUMBER, Store Preset NUMBER [FAMILY], Group NUMBER Reference, Palette FAMILY NUMBER Mode Reference|Absolute, Update, Clear, Undo, Please";
    let lower = word.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "fixture"
            | "group"
            | "thru"
            | "plus"
            | "minus"
            | "next"
            | "last"
            | "at"
            | "intensity"
            | "color"
            | "position"
            | "beam"
            | "preset"
            | "cue"
            | "store"
            | "fade"
            | "delay"
            | "please"
            | "full"
            | "out"
    ) && !known(word)
    {
        return Ok(WORDS.into());
    }
    let line = |a: &Action| format!("  {}: {}", a.form, a.name);
    if word.is_empty() {
        let all = Kind::ALL.map(|kind| {
            let of = ACTIONS.iter().filter(|a| a.kind == kind).map(line);
            format!("{}\n{}", kind.name(), of.collect::<Vec<_>>().join("\n"))
        });
        return Ok(all.join("\n") + "\n" + WORDS + "\nhelp WORD tells more about one of them");
    }
    let mut lines: Vec<String> = ACTIONS
        .iter()
        .filter(|a| a.word() == word)
        .map(line)
        .collect();
    if lines.is_empty() {
        return Err(unknown(word));
    }
    if matches!(word, "group" | "preset") {
        lines.push(WORDS.into());
    }
    if word == "midi" {
        lines.push("  MIDI Show Control: midi NAME msc DEVICE|off; midi msc send NAME DEVICE; midi msc send off; midi msc test CUE. Device 0–127, off at startup, local terminal only. Go, Stop and Resume; Load not supported. Stop/Resume pause all lists.".into());
    }
    let more = MORE.iter().filter(|(of, _)| *of == word);
    lines.extend(more.map(|(_, text)| format!("  {text}")));
    Ok(lines.join("\n"))
}

pub fn unknown(word: &str) -> String {
    format!("unknown command {word}. help shows what there is")
}

/// What to say when `word` was not used as it can be.
pub fn wrong_use(word: &str) -> String {
    format!("wrong use of {word}\n{}", help(word).unwrap_or_default())
}

/// What a command does, as the name of its action.
pub fn name_of(line: &str) -> Option<&'static str> {
    action_of(line).map(|a| a.name)
}

/// Whether a button of a MIDI or OSC control can do this: what plays, selects,
/// sets values or runs effects. `sets` is whether the first word is something
/// that a unit can do. Not undo and redo: they can bring back where the light
/// was sent before, and inputs come over the network.
pub fn for_control(line: &str, sets: bool, taken: &Taken) -> bool {
    match crate::words::translate_beside(line, taken) {
        Ok(Some(lines)) => lines.iter().all(|l| for_control_plain(l, sets)),
        Ok(None) => for_control_plain(line, sets),
        Err(_) => false,
    }
}

fn for_control_plain(line: &str, sets: bool) -> bool {
    let word = line.split(' ').next().unwrap_or_default();
    if matches!(word, "undo" | "redo") {
        return false;
    }
    match action_of(line) {
        Some(a) => matches!(a.kind, Play | Select | Values | Effects),
        // A value of the units is not in the list by name.
        None => sets && !known(word),
    }
}

/// The action that a command is.
pub(crate) fn action_of(line: &str) -> Option<&'static Action> {
    // Before the forms by their end, as an expression can end in off or new.
    let mut said = line.split(' ');
    if said.next() == Some("variable") && said.any(|w| w == "=") {
        let form = "variable NAME = EXPRESSION";
        return ACTIONS.iter().find(|a| a.form == form);
    }
    // These start as the plain one, and only their end tells them apart.
    for form in [
        "place UNITS off",
        "variable NAME off",
        "variable NAME new",
        "snapshot [NUMBER] NAME save",
        "snapshot SNAPSHOT off",
    ] {
        let word = form.split(' ').next().unwrap_or_default();
        let end = &form[form.rfind(' ').unwrap_or_default()..];
        if line.split(' ').next() == Some(word) && line.ends_with(end) {
            return ACTIONS.iter().find(|a| a.form == form);
        }
    }
    // A group can have `at target` in its name, before a point.
    let words: Vec<&str> = line.split(' ').collect();
    // A spread by place starts as the plain one too, and so do these. follow is
    // also the word for a cue that starts by itself.
    let by_form = match words[..] {
        // First, as the name of a song can have any words in it.
        ["song", "add", ..] => Some("song add NAME"),
        ["song", _, "name", ..] => Some("song NUMBER name NAME"),
        ["song", _, "do", ..] => Some("song NUMBER do COMMAND"),
        ["song", _, "move", _] => Some("song NUMBER move NUMBER"),
        ["song", _, "off"] => Some("song NUMBER off"),
        // First, as the name of an entry can have any words in it.
        ["calendar", "add", ..] => Some("calendar add [FREE] NAME at WHEN do COMMAND"),
        ["calendar"] => Some("calendar"),
        ["outside"] => Some("outside"),
        ["outside", "file", ..] => Some("outside file FILE|off"),
        ["outside", "link", ..] => Some("outside link URL|off"),
        ["outside", .., "off"] => Some("outside NAME off"),
        ["outside", .., "catch", "up", "do", _] => Some("outside NAME catch up do COMMAND"),
        ["outside", ..] => Some("outside NAME [skip] do COMMAND"),
        ["timeline", "add", ..] => Some("timeline add [FREE] NAME [rate RATE]"),
        ["timeline"] => Some("timeline"),
        ["timeline", _] => Some("timeline NUMBER"),
        ["timeline", _, "at", ..] => Some("timeline NUMBER at TIME do COMMAND"),
        ["timeline", _, "name", ..] => Some("timeline NUMBER name NAME"),
        ["timeline", _, "event", _, "at", _, "do", ..] => {
            Some("timeline NUMBER event EVENT at TIME do COMMAND")
        }
        ["timeline", _, "event", _, "at", ..] => Some("timeline NUMBER event EVENT at TIME"),
        ["timeline", _, "event", _, "do", ..] => Some("timeline NUMBER event EVENT do COMMAND"),
        ["timeline", _, "marker", "at", ..] => Some("timeline NUMBER marker at TIME NAME"),
        ["timeline", _, "marker", _, "at", ..] => Some("timeline NUMBER marker MARKER at TIME"),
        ["timeline", _, "marker", _, "name", ..] => Some("timeline NUMBER marker MARKER name NAME"),
        ["timeline", _, "marker", ..] => Some("timeline NUMBER marker MARKER off"),
        ["timeline", _, "event", ..] => Some("timeline NUMBER event EVENT off"),
        ["timeline", _, "quantize", ..] => {
            Some("timeline NUMBER quantize COUNT frames|seconds|beats")
        }
        ["timeline", _, "record"] => Some("timeline NUMBER record"),
        ["timeline", _, "record", ..] => Some("timeline NUMBER record off"),
        ["timeline", _, "source", _] => Some("timeline NUMBER source clock|TRACK"),
        ["timeline", _, "offset", _] => Some("timeline NUMBER offset OFFSET|off"),
        ["timeline", _, "start"] => Some("timeline NUMBER start"),
        ["timeline", _, "pause"] => Some("timeline NUMBER pause"),
        ["timeline", _, "stop"] => Some("timeline NUMBER stop"),
        ["timeline", _, "go", _] => Some("timeline NUMBER go TIME"),
        ["timecode"] => Some("timecode"),
        ["timecode", _, "name", ..] => Some("timecode NUMBER name [NAME]"),
        ["timecode", _, "source", "mtc", ..] => Some("timecode NUMBER source mtc NAME"),
        ["timecode", _, "source", "ltc", ..] => Some("timecode NUMBER source ltc NAME"),
        ["timecode", _, "source", "artnet", ..] => Some("timecode NUMBER source artnet CARD"),
        ["timecode", _, "source", "off"] => Some("timecode NUMBER source off"),
        ["timecode", _, "rate", _] => Some("timecode NUMBER rate RATE|received"),
        ["timecode", _, "offset", _] => Some("timecode NUMBER offset OFFSET|off"),
        ["timecode", _, "loss", "stop"] => Some("timecode NUMBER loss stop"),
        ["timecode", _, "loss", "run", _] => Some("timecode NUMBER loss run SECONDS"),
        ["calendar", "on" | "off"] => Some("calendar on|off"),
        ["calendar", "place", "off"] => Some("calendar place off"),
        ["calendar", "place", ..] => Some("calendar place LATITUDE LONGITUDE"),
        ["calendar", _, "at", ..] => Some("calendar NUMBER at WHEN"),
        ["calendar", _, "do", ..] => Some("calendar NUMBER do COMMAND"),
        ["calendar", _, "name", ..] => Some("calendar NUMBER name NAME"),
        ["calendar", _, "on" | "off"] => Some("calendar NUMBER on|off"),
        ["speedmaster", _, "tap"] => Some("speedmaster NUMBER tap"),
        ["speedmaster", _, "one"] => Some("speedmaster NUMBER one"),
        ["speedmaster", _, "name", ..] => Some("speedmaster NUMBER name [NAME]"),
        ["gel", "import" | "import!", _, _, ..] => Some("gel import BOOK NUMBER FILE [NAME]"),
        ["emitter", "import" | "import!", _, ..] => {
            Some("emitter import TYPE ATTRIBUTE FILE measured|manufacturer|estimated")
        }
        ["emitter", ..] => Some("emitter TYPE"),
        ["speedmaster", _, "sync", _] => Some("speedmaster NUMBER sync hand|midi|link|sound"),
        ["speed", "by", _, ..] | ["speed", _, "by", _, ..] => Some("speed [ATTRIBUTE] by NAME|off"),
        ["follow", "by", _, ..] | ["follow", _, "by", _, ..] => Some("follow [ATTRIBUTE] by NAME"),
        // With a number first it is a cue that starts by itself.
        ["follow", _, _] => Some("follow CUE SECONDS|off"),
        ["follow", n, ..] if n.parse::<f64>().is_ok() => Some("follow CUE SECONDS|off"),
        ["follow", _, _, _, ..] => Some("follow ATTRIBUTE PERCENT NAME"),
        ["tempo", _, _, ..] => Some("tempo CUE BPM|off"),
        ["map", _, "variable", ..] => Some("map INPUT variable NAME"),
        ["map", _, "master", ..] => Some("map INPUT master [NAME]"),
        ["map", _, "level", ..] => Some("map INPUT level LIST"),
        ["map", _, "do", ..] => Some("map INPUT do COMMAND"),
        ["map", _, "let", "go", ..] => Some("map INPUT let go COMMAND"),
        ["map", _, "off"] => Some("map INPUT off"),
        ["midi"] => Some("midi"),
        ["midi", "clock", "off"] => Some("midi clock off"),
        ["midi", .., "off"] => Some("midi NAME off"),
        ["midi", .., "on"] => Some("midi NAME on"),
        ["midi", "clock", ..] => Some("midi clock NAME"),
        ["sound"] => Some("sound"),
        ["sound", "follow", "off"] => Some("sound follow off"),
        ["sound", "follow", ..] => Some("sound follow VARIABLE all|low|high [GAIN]"),
        ["sound", "input", "off"] => Some("sound input off"),
        ["sound", "input", ..] => Some("sound input NAME"),
        ["sound", "beat", "half" | "double" | "normal"] => Some("sound beat half|double|normal"),
        ["spread", .., "along", _] => Some("spread [ATTRIBUTE] PERCENT along x|y|z"),
        ["spread", .., "from", _, _, _] => Some("spread [ATTRIBUTE] PERCENT from X Y Z"),
        ["effect", _, "new", "focus" | "colour", ..] => Some("effect FREE new focus|colour"),
        ["effect", _, "new", ..] => {
            Some("effect FREE new step|absolute|linear|random [ATTRIBUTES]")
        }
        // The value tells these two apart, not the words before it.
        ["effect", _, "set", "run", _, "cycles"] => Some("effect NUMBER set run NUMBER cycles"),
        ["effect", _, "set", "run", _] => Some("effect NUMBER set run on|SECONDS"),
        ["effect", _, "set", ..] => return set_action(&words[3..]),
        ["effect", _, "add", _] => Some("effect NUMBER add ATTRIBUTE"),
        ["effect", _, "remove", _] => Some("effect NUMBER remove ATTRIBUTE"),
        ["effect", _, part @ ("action" | "step"), _, "thru", _, ref rest @ ..] => {
            part_form(part, rest)
        }
        ["effect", _, part @ ("action" | "step"), _, ref rest @ ..] => part_form(part, rest),
        _ => None,
    };
    if let Some(form) = by_form {
        return ACTIONS.iter().find(|a| a.form == form);
    }
    let point = matches!(words[..], [.., "at", _, _, _]);
    if line.starts_with("aim ") && line.contains(" at target ") && !point {
        return ACTIONS
            .iter()
            .find(|a| a.form == "aim UNITS at target NAME");
    }
    let fits = |a: &&Action| {
        let start = a.start();
        let rest = line.strip_prefix(start);
        !start.is_empty() && rest.is_some_and(|r| r.is_empty() || r.starts_with(' '))
    };
    let found = ACTIONS.iter().filter(fits);
    // Of those with the same start, the first is the plainest.
    let mut best: Option<&Action> = None;
    for a in found {
        if best.is_none_or(|b| a.start().len() > b.start().len()) {
            best = Some(a);
        }
    }
    best
}

/// The form for `effect NUMBER action K` or `step K` with these words after it.
fn part_form(part: &str, rest: &[&str]) -> Option<&'static str> {
    let end = match rest {
        ["take"] => "take",
        ["units"] => "units",
        ["insert"] => "insert",
        ["delete"] => "delete",
        ["preset", ..] | ["on" | "off", "preset", ..] => "preset PRESET",
        ["time" | "dwell" | "step" | "in" | "decay", _] => "SECONDS",
        [_, "background", ..] | ["on" | "off", _, "background", ..] => "background [AMOUNT]",
        [_, ..] => "ATTRIBUTE PERCENT",
        [] => return None,
    };
    let start = format!("effect NUMBER {part} NUMBER ");
    let fits = |a: &&Action| a.form.starts_with(&start) && a.form.ends_with(end);
    ACTIONS.iter().find(fits).map(|a| a.form)
}

/// The action for `effect NUMBER set` with these words after it.
fn set_action(words: &[&str]) -> Option<&'static Action> {
    // The form with the most words of its property, also after an attribute.
    let fits = |a: &'static Action| {
        let form = a.form.strip_prefix("effect NUMBER set ")?;
        let channel = form.strip_prefix("ATTRIBUTE ");
        let skip = usize::from(channel.is_some());
        let lower = |w: &&str| w.chars().all(|c| c.is_ascii_lowercase());
        let fixed: Vec<&str> = channel
            .unwrap_or(form)
            .split(' ')
            .take_while(lower)
            .collect();
        let found = words.get(skip..)?.starts_with(&fixed);
        found.then_some((fixed.len() + skip, a))
    };
    ACTIONS
        .iter()
        .filter_map(fits)
        .max_by_key(|f| f.0)
        .map(|f| f.1)
}

/// What comes after `snapshot`, if it saves or removes one: what it is for, and
/// `save` or `off`. Without either, the snapshot is used.
pub fn snapshot_change(rest: &str) -> Option<(&str, &str)> {
    let (which, last) = rest.trim().rsplit_once(char::is_whitespace)?;
    matches!(last, "save" | "off").then(|| (which.trim_end(), last))
}

/// Whether this is `programmer give`, which is only done by the person at the
/// computer or a user on the network, at once. It is never kept for later.
pub fn is_give(line: &str) -> bool {
    let mut words = line.split_whitespace();
    words.next() == Some("programmer") && words.next() == Some("give")
}

/// Whether this turns a network off or on, which only the person at the
/// computer does, at once. It is never kept for later.
pub fn is_switch(line: &str) -> bool {
    matches!(
        line.split_whitespace().next(),
        Some("network" | "send" | "yes")
    )
}

/// Whether this chooses the source of a timecode track, which only the person
/// at the computer does, at once. It is never kept for later.
pub fn is_source(line: &str) -> bool {
    let mut words = line.split_whitespace();
    words.next() == Some("timecode") && words.nth(1) == Some("source")
}

/// Whether this changes the calendar, also the outside one. It is never kept for later, and other
/// programs cannot do it.
pub fn changes_calendar(line: &str) -> bool {
    let mut words = line.split_whitespace();
    match words.next() {
        Some("calendar" | "outside") => words.next().is_some(),
        Some("delete") => words.next() == Some("calendar"),
        _ => false,
    }
}

/// Whether this makes, changes or removes a timeline. What plays one does
/// not. It is never kept for later, and other programs cannot do it.
pub fn changes_timeline(line: &str) -> bool {
    let mut words = line.split_whitespace();
    match words.next() {
        Some("timeline") => match (words.next(), words.next()) {
            (Some("add"), _) => true,
            (_, Some("start" | "pause" | "stop" | "go")) | (_, None) => false,
            _ => true,
        },
        Some("delete") => words.next() == Some("timeline"),
        _ => false,
    }
}

/// Whether a macro can do this: all but what is about files or only tells
/// something, and what changes a macro, a key, an input, the setlist or the
/// calendar, chooses inputs, or goes back.
pub fn is_step(line: &str) -> bool {
    is_step_beside(line, &Taken::default())
}

/// [`is_step`] on a desk with these attributes.
pub fn is_step_beside(line: &str, taken: &Taken) -> bool {
    match crate::words::translate_beside(line, taken) {
        Ok(Some(lines)) => lines.iter().all(|l| is_step_plain(l)),
        Ok(None) => is_step_plain(line),
        Err(_) => false,
    }
}

fn is_step_plain(line: &str) -> bool {
    let word = line.split(' ').next().unwrap_or_default();
    let mut same = ACTIONS.iter().filter(|a| a.word() == word).peekable();
    let not = [
        "undo", "redo", "record", "macro", "add", "insert", "cut", "key", "map", "song", "midi",
        "sound", "backup", "main", "lock", "unlock", "network", "calendar", "outside",
    ]
    .contains(&word);
    let tells = same.peek().is_some() && same.clone().all(|a| a.kind == Tell);
    !(not
        || tells
        || is_give(line)
        || changes_calendar(line)
        || changes_timeline(line)
        || is_source(line)
        || is_gel_save(line)
        || is_gel_import(line)
        || word == "emitter"
        || same
            .any(|a| (a.kind == File && a.word() != "gel") || (a.kind == Tell && a.form == line)))
}

/// Whether this is `gel save BOOK NUMBER [NAME]`, which writes a file. A book
/// named save still goes for `gel save NUMBER`.
pub fn is_gel_save(line: &str) -> bool {
    let words: Vec<&str> = line.split_whitespace().collect();
    matches!(words[..], ["gel", "save", _, _, ..])
}

/// Whether this is `gel import BOOK NUMBER FILE`, or `gel import!`, which
/// writes a file.
pub fn is_gel_import(line: &str) -> bool {
    let words: Vec<&str> = line.split_whitespace().collect();
    matches!(words[..], ["gel", "import" | "import!", _, _, ..])
}

/// Whether this is `emitter import`, or `emitter import!`.
pub fn is_emitter_import(line: &str) -> bool {
    let words: Vec<&str> = line.split_whitespace().collect();
    matches!(words[..], ["emitter", "import" | "import!", _, ..])
}

/// For the page.
pub fn json() -> Value {
    // Quitting and taking over are for the terminal.
    let here = ACTIONS
        .iter()
        .filter(|a| !a.word().starts_with('q') && !["backup", "main"].contains(&a.word()));
    let all = here.map(|a| {
        json!({
            "kind": a.kind.name(),
            "form": a.form,
            "start": a.start(),
            "asks": a.asks(),
            "tells": a.kind == Tell,
            "name": a.name,
        })
    });
    Value::Array(all.collect())
}

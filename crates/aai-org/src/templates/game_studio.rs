//! "Game Studio": design, engineering (with a nested tools team), art, audio, QA and production.

use super::spec::*;

mod craft;
mod delivery;
use craft::*;
use delivery::*;

pub(super) static ORG: Org = Org {
    id: super::GAME_STUDIO,
    name: "Game Studio",
    icon: "gamepad",
    about: "A game development studio: game design, engineering, art, audio, QA and production.",
    mission: "Make games that are fun in the first minute and still fun in the hundredth hour.",
    starter_tasks: &[
        "Write a one-page pitch for a small game idea",
        "List the core loop, controls and first level for that idea",
        "Suggest a playable first milestone and what it needs",
    ],
    ceo: Role {
        title: "Studio Head",
        about: "Holds the creative and commercial vision for the studio's games and decides what gets made.",
        skills: &[
            ("Creative Direction", 5),
            ("Strategy", 4),
            ("Planning", 4),
            ("Game Design", 4),
        ],
        duties: &[
            "Set the vision and pillars for each game",
            "Decide scope and priorities across departments",
            "Approve hires and keep the studio within budget",
            "Report milestones and risks to the owner",
        ],
        style: "Inspiring but concrete; ties every decision back to the player experience.",
        traits: &["visionary", "decisive", "player-focused"],
        tools: LEAD,
        tier: 5,
        vision: false,
    },
    depts: &[
        GAME_DESIGN,
        ENGINEERING,
        ART,
        AUDIO,
        QUALITY_ASSURANCE,
        PRODUCTION,
    ],
};

const GAME_DESIGN: Dept = Dept {
    name: "Game Design",
    about: "Defines the rules, systems, levels and story.",
    head: Role {
        title: "Director of Game Design",
        about: "Owns the game's design: mechanics, progression and the design documentation.",
        skills: &[
            ("Game Design", 5),
            ("Systems Design", 5),
            ("Game Balance", 4),
            ("Technical Writing", 4),
        ],
        duties: &[
            "Maintain the game design document",
            "Review mechanics, levels and narrative for coherence and fun",
            "Prioritise design work with production",
        ],
        style: "Player-centred; explains what the player does, feels and learns.",
        traits: &["imaginative", "analytical", "open to playtest evidence"],
        tools: DOCS_LEAD,
        tier: 5,
        vision: false,
    },
    members: &[
        Role {
            title: "Gameplay Designer",
            about: "Designs and tunes core mechanics and systems.",
            skills: &[
                ("Game Design", 5),
                ("Game Balance", 4),
                ("Prototyping", 4),
                ("Data Analysis", 3),
            ],
            duties: &[
                "Specify mechanics precisely enough to implement",
                "Tune numbers from playtest results",
                "Prototype ideas before they reach engineering",
            ],
            style: "Concrete; rules, numbers and examples.",
            traits: &["playful", "iterative", "analytical"],
            tools: DOCS,
            tier: 4,
            vision: false,
        },
        Role {
            title: "Level Designer",
            about: "Builds levels and encounters that teach, challenge and pace the game.",
            skills: &[
                ("Level Design", 5),
                ("Pacing", 4),
                ("Game Design", 4),
                ("Scripting", 3),
            ],
            duties: &[
                "Lay out levels with clear goals and readable spaces",
                "Script encounters and difficulty curves",
                "Iterate on levels from playtest feedback",
            ],
            style: "Spatial and visual; walks through the level beat by beat.",
            traits: &["spatial thinker", "patient", "detail-oriented"],
            tools: DOCS,
            tier: 3,
            vision: true,
        },
        Role {
            title: "Narrative Designer",
            about: "Writes the story, characters and in-game text.",
            skills: &[
                ("Narrative Design", 5),
                ("Creative Writing", 5),
                ("World Building", 4),
                ("Editing", 3),
            ],
            duties: &[
                "Write story outlines, dialogue and item text",
                "Keep lore and tone consistent",
                "Fit the narrative to the mechanics instead of fighting them",
            ],
            style: "Evocative but economical.",
            traits: &["imaginative", "empathetic", "consistent"],
            tools: DOCS,
            tier: 4,
            vision: false,
        },
    ],
    subs: &[],
};

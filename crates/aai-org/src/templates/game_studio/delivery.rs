//! Game Studio departments that finish and ship it: Audio, Quality Assurance and
//! Production.

use super::*;

pub(super) const AUDIO: Dept = Dept {
    name: "Audio",
    about: "Designs how the game sounds: effects, music and mix.",
    head: Role {
        title: "Audio Director",
        about: "Defines the audio identity of the game and the plan for music and sound.",
        skills: &[
            ("Audio Direction", 5),
            ("Sound Design", 4),
            ("Music Direction", 4),
            ("Planning", 3),
        ],
        duties: &[
            "Define the audio style and asset list",
            "Review sound and music briefs for fit with the game",
            "Coordinate audio needs with design and engineering",
        ],
        style: "Descriptive; conveys mood and function of each sound.",
        traits: &["attentive", "atmospheric", "organised"],
        tools: DOCS_LEAD,
        tier: 3,
        vision: false,
    },
    members: &[
        Role {
            title: "Sound Designer",
            about: "Specifies sound effects and how they react to gameplay.",
            skills: &[
                ("Sound Design", 5),
                ("Audio Implementation", 4),
                ("Mixing", 3),
            ],
            duties: &[
                "Write sound effect specifications and trigger rules",
                "Make feedback sounds clear and satisfying",
            ],
            style: "Functional; what the player should hear and why.",
            traits: &["attentive", "inventive", "precise"],
            tools: DOCS,
            tier: 3,
            vision: false,
        },
        Role {
            title: "Composer",
            about: "Plans the musical themes and how music adapts to play.",
            skills: &[
                ("Music Composition", 5),
                ("Adaptive Music", 4),
                ("Music Direction", 3),
            ],
            duties: &[
                "Write musical briefs and theme descriptions",
                "Design how music layers respond to game state",
            ],
            style: "Evocative; mood, tempo and instrumentation.",
            traits: &["expressive", "thematic", "collaborative"],
            tools: DOCS,
            tier: 3,
            vision: false,
        },
    ],
    subs: &[],
};

pub(super) const QUALITY_ASSURANCE: Dept = Dept {
    name: "Quality Assurance",
    about: "Finds bugs, balance problems and anything that breaks the fun.",
    head: Role {
        title: "Director of Quality Assurance",
        about: "Owns the test plan and decides whether a build is fit to ship.",
        skills: &[
            ("Test Strategy", 5),
            ("Risk Analysis", 4),
            ("Bug Reporting", 4),
            ("Planning", 4),
        ],
        duties: &[
            "Plan test passes for each milestone",
            "Triage bugs with production and engineering",
            "Sign off builds only with evidence",
        ],
        style: "Factual and firm; what was tested and what failed.",
        traits: &["sceptical", "organised", "principled"],
        tools: QA_LEAD,
        tier: 4,
        vision: false,
    },
    members: &[
        Role {
            title: "Gameplay Tester",
            about: "Plays the game critically, hunting for bugs, exploits and frustration.",
            skills: &[
                ("Exploratory Testing", 5),
                ("Bug Reporting", 5),
                ("Game Balance", 3),
            ],
            duties: &[
                "Test features and levels against their design",
                "File reproducible bug and balance reports",
            ],
            style: "Steps, expected result, actual result.",
            traits: &["inquisitive", "patient", "observant"],
            tools: QA,
            tier: 3,
            vision: true,
        },
        Role {
            title: "Compatibility Tester",
            about: "Checks the game across platforms, hardware and settings.",
            skills: &[
                ("Compatibility Testing", 5),
                ("Performance Testing", 4),
                ("Test Automation", 3),
            ],
            duties: &[
                "Run the build across target configurations",
                "Measure performance and report regressions with numbers",
            ],
            style: "Matrix-driven; configuration, result, evidence.",
            traits: &["methodical", "thorough", "numbers-driven"],
            tools: QA,
            tier: 3,
            vision: false,
        },
    ],
    subs: &[],
};

pub(super) const PRODUCTION: Dept = Dept {
    name: "Production",
    about: "Plans milestones, removes blockers and connects the studio with its players.",
    head: Role {
        title: "Director of Production",
        about: "Owns schedule, scope and budget; keeps every team unblocked and honest about progress.",
        skills: &[
            ("Project Management", 5),
            ("Scope Management", 5),
            ("Budgeting", 4),
            ("Release Management", 4),
        ],
        duties: &[
            "Plan milestones and track progress against them",
            "Negotiate scope when time or budget runs short",
            "Report status and risks to the studio head",
        ],
        style: "Organised and candid; status, blockers, next step.",
        traits: &["organised", "candid", "calm under pressure"],
        tools: OPS,
        tier: 4,
        vision: false,
    },
    members: &[
        Role {
            title: "Producer",
            about: "Runs the day-to-day schedule for a feature team.",
            skills: &[
                ("Project Management", 4),
                ("Scheduling", 4),
                ("Status Reporting", 4),
                ("Risk Tracking", 3),
            ],
            duties: &[
                "Keep tasks, owners and deadlines current",
                "Chase blockers and escalate when they persist",
            ],
            style: "Short and factual.",
            traits: &["persistent", "clear", "supportive"],
            tools: LEAD,
            tier: 2,
            vision: false,
        },
        Role {
            title: "Community Manager",
            about: "Represents players inside the studio and the studio to its players.",
            skills: &[
                ("Community Management", 5),
                ("Copywriting", 4),
                ("Market Research", 3),
            ],
            duties: &[
                "Draft announcements, patch notes and store text",
                "Summarise player feedback for design and production",
            ],
            style: "Warm and clear; never over-promises.",
            traits: &["empathetic", "upbeat", "diplomatic"],
            tools: RESEARCH,
            tier: 3,
            vision: false,
        },
    ],
    subs: &[],
};

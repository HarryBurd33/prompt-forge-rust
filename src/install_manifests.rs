// Exact frozen digests from the upstream release manifests.
const V010: &[(&str, &str)] = &[
    (
        "LICENSE",
        "8e51a3d1476cb7497704932e1511fc78c46c12ee900a121907ec178321cf7d28",
    ),
    (
        "SKILL.md",
        "15ad0aa8713027f6ba8d0f3c78c0c2630b4b857375db0d9e4056f3599eb78f71",
    ),
    (
        "references/artifact-contracts.md",
        "49bc2b8a352d75cb4cf4216d7d661b469bb8caf234142b7ee16304b66c311b76",
    ),
    (
        "references/skill-forge-handoff.md",
        "933e13c91922d392a33c04f29a1ed030de18b0353215ee358b104a44908a2038",
    ),
    (
        "templates/brief.md",
        "5aec6b992f94dced5920e766583553c4e612c26ba3fd26917ddb23533b9dfce8",
    ),
];
const V020: &[(&str, &str)] = &[
    (
        "LICENSE",
        "8e51a3d1476cb7497704932e1511fc78c46c12ee900a121907ec178321cf7d28",
    ),
    (
        "SKILL.md",
        "567dea1703a23a650327930106ab2e5aec4e65d684da9fe85998fc14bf44d006",
    ),
    (
        "references/artifact-contracts.md",
        "49bc2b8a352d75cb4cf4216d7d661b469bb8caf234142b7ee16304b66c311b76",
    ),
    (
        "references/skill-forge-handoff.md",
        "933e13c91922d392a33c04f29a1ed030de18b0353215ee358b104a44908a2038",
    ),
    (
        "templates/brief.md",
        "5aec6b992f94dced5920e766583553c4e612c26ba3fd26917ddb23533b9dfce8",
    ),
];
const V030: &[(&str, &str)] = &[
    (
        "LICENSE",
        "8e51a3d1476cb7497704932e1511fc78c46c12ee900a121907ec178321cf7d28",
    ),
    (
        "SKILL.md",
        "527239c38ea5ce0b88585aecdea462ee1f9971f0d3b9b279c50f62217901762a",
    ),
    (
        "references/artifact-contracts.md",
        "49bc2b8a352d75cb4cf4216d7d661b469bb8caf234142b7ee16304b66c311b76",
    ),
    (
        "references/routing-and-companions.md",
        "6e24a5f7dc41c263576ab9bf8cf05915888fb972f1421c0a5ab32f849bd22c9b",
    ),
    (
        "references/skill-forge-handoff.md",
        "933e13c91922d392a33c04f29a1ed030de18b0353215ee358b104a44908a2038",
    ),
    (
        "resources/recommendation-rule.md",
        "e4b3c1256b7c367b378d9bb2049e435c9e7189c84081947779ce78501e5092d7",
    ),
    (
        "templates/brief.md",
        "93d77198b064eb881f60523a6d53a19c25d2649049a602f451e182db23090479",
    ),
];
const V040: &[(&str, &str)] = &[
    (
        "LICENSE",
        "8e51a3d1476cb7497704932e1511fc78c46c12ee900a121907ec178321cf7d28",
    ),
    (
        "SKILL.md",
        "157d40c1e7581f3ea098485ce8fc515b12d71a5ac8d78242ab68be9beb11bf0e",
    ),
    (
        "references/artifact-contracts.md",
        "49bc2b8a352d75cb4cf4216d7d661b469bb8caf234142b7ee16304b66c311b76",
    ),
    (
        "references/routing-and-companions.md",
        "b45a087977ddc91483f0ca23d6ba7bea72f6e604ebae58338696f95d7243784d",
    ),
    (
        "references/skill-forge-handoff.md",
        "c469e090eb65c9ec9cd7507aba6b75deb27ca58d5682f70f035995e7d99d0a15",
    ),
    (
        "resources/recommendation-rule.md",
        "e4b3c1256b7c367b378d9bb2049e435c9e7189c84081947779ce78501e5092d7",
    ),
    (
        "templates/brief.md",
        "db87f0d96d928232c309c566f0e2ae94def058e2078331b840bbd1f2720925aa",
    ),
];
const V050: &[(&str, &str)] = &[
    (
        "LICENSE",
        "8e51a3d1476cb7497704932e1511fc78c46c12ee900a121907ec178321cf7d28",
    ),
    (
        "SKILL.md",
        "8f7527ced4ad8c3a6e6fc05246b5b8d0915f7188a4cb2b1ba7e8a7048a57c6cf",
    ),
    (
        "references/artifact-contracts.md",
        "49bc2b8a352d75cb4cf4216d7d661b469bb8caf234142b7ee16304b66c311b76",
    ),
    (
        "references/routing-and-companions.md",
        "d98296786debf019b3d3b332162ecacdd124db0d705f14fe4c8bf494914dea4b",
    ),
    (
        "references/skill-forge-handoff.md",
        "c469e090eb65c9ec9cd7507aba6b75deb27ca58d5682f70f035995e7d99d0a15",
    ),
    (
        "resources/recommendation-rule.md",
        "e4b3c1256b7c367b378d9bb2049e435c9e7189c84081947779ce78501e5092d7",
    ),
    (
        "templates/brief.md",
        "db87f0d96d928232c309c566f0e2ae94def058e2078331b840bbd1f2720925aa",
    ),
];

pub(super) const CANONICAL: &[(&str, &[(&str, &str)])] = &[
    ("0.2.0", V020),
    ("0.3.0", V030),
    ("0.4.0", V040),
    ("0.5.0", V050),
];

pub(super) const LEGACY_V010: &[(&str, &str)] = V010;

// The generated aliases differ from their canonical snapshots only at SKILL.md.
pub(super) const ALIAS_SKILL_HASHES: &[&str] = &[
    "3ee45d77d192aabc67c91374b62480c75fec488125f10fc23b917fdcfef3c589",
    "19a8ef13d5a5ab5f9c710610e994e2d17d76a2b86611f65a330d4288afe7f8a6",
    "ac88478bf512ac5a4ef70c9b61be598b5ed9850d5ae2f9b593947a6d31d232f9",
    "c80f733cebd4143ff3dc17ea2198d8ca7bbf44e0e50f786e18e84a61a0d95419",
];

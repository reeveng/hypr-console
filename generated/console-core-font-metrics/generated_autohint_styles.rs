



#[rustfmt::skip]
pub const SCRIPT_CLASSES: &[ScriptClass] = &[
    ScriptClass {
        name: "Adlam",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Adlm"); value }),
        hint_top_to_bottom: false,
        std_chars: "𞤌 𞤮",
        blues: &[
            ("𞤌 𞤅 𞤈 𞤏 𞤔 𞤚", BlueZones::TOP),
            ("𞤂 𞤖", BlueZones::NONE),
            ("𞤬 𞤮 𞤻 𞤼 𞤾", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("𞤤 𞤨 𞤩 𞤭 𞤴 𞤸 𞤺 𞥀", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Arabic",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Arab"); value }),
        hint_top_to_bottom: false,
        std_chars: "ل ح ـ",
        blues: &[
            ("ا إ ل ك ط ظ", BlueZones::TOP),
            ("ت ث ط ظ ك", BlueZones::NONE),
            ("ـ", BlueZones::NEUTRAL),
        ],
    },
    ScriptClass {
        name: "Armenian",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Armn"); value }),
        hint_top_to_bottom: false,
        std_chars: "ս Ս",
        blues: &[
            ("Ա Մ Ւ Ս Բ Գ Դ Օ", BlueZones::TOP),
            ("Ւ Ո Դ Ճ Շ Ս Տ Օ", BlueZones::NONE),
            ("ե է ի մ վ ֆ ճ", BlueZones::TOP),
            ("ա յ ւ ս գ շ ր օ", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("հ ո ճ ա ե ծ ս օ", BlueZones::NONE),
            ("բ ը ի լ ղ պ փ ց", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Avestan",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Avst"); value }),
        hint_top_to_bottom: false,
        std_chars: "𐬚",
        blues: &[
            ("𐬀 𐬁 𐬐 𐬛", BlueZones::TOP),
            ("𐬀 𐬁", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Bamum",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Bamu"); value }),
        hint_top_to_bottom: false,
        std_chars: "ꛁ ꛯ",
        blues: &[
            ("ꚧ ꚨ ꛛ ꛉ ꛁ ꛈ ꛫ ꛯ", BlueZones::TOP),
            ("ꚭ ꚳ ꚶ ꛬ ꚢ ꚽ ꛯ ꛲", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Bengali",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Beng"); value }),
        hint_top_to_bottom: true,
        std_chars: "০ ৪",
        blues: &[
            ("ই ট ঠ ি ী ৈ ৗ", BlueZones::TOP),
            ("ও এ ড ত ন ব ল ক", BlueZones::TOP),
            ("অ ড ত ন ব ভ ল ক", ({ let Ok(explicit_value) = ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::NEUTRAL); explicit_value }).union(BlueZones::X_HEIGHT); explicit_value })),
            ("অ ড ত ন ব ভ ল ক", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Buhid",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Buhd"); value }),
        hint_top_to_bottom: false,
        std_chars: "ᝋ ᝏ",
        blues: &[
            ("ᝐ ᝈ", BlueZones::TOP),
            ("ᝅ ᝊ ᝎ", BlueZones::TOP),
            ("ᝂ ᝃ ᝉ ᝌ", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("ᝀ ᝃ ᝆ ᝉ ᝋ ᝏ ᝑ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Chakma",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Cakm"); value }),
        hint_top_to_bottom: false,
        std_chars: "𑄤 𑄉 𑄛",
        blues: &[
            ("𑄃 𑄅 𑄉 𑄙 𑄗", BlueZones::TOP),
            ("𑄅 𑄛 𑄝 𑄗 𑄓", BlueZones::NONE),
            ("𑄖𑄳𑄢 𑄘𑄳𑄢 𑄙𑄳𑄢 𑄤𑄳𑄢 𑄥𑄳𑄢", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Canadian Syllabics",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Cans"); value }),
        hint_top_to_bottom: false,
        std_chars: "ᑌ ᓚ",
        blues: &[
            ("ᗜ ᖴ ᐁ ᒣ ᑫ ᑎ ᔑ ᗰ", BlueZones::TOP),
            ("ᗶ ᖵ ᒧ ᐃ ᑌ ᒍ ᔑ ᗢ", BlueZones::NONE),
            ("ᓓ ᓕ ᓀ ᓂ ᓄ ᕄ ᕆ ᘣ", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("ᕃ ᓂ ᓀ ᕂ ᓗ ᓚ ᕆ ᘣ", BlueZones::NONE),
            ("ᐪ ᙆ ᣘ ᐢ ᒾ ᣗ ᔆ", BlueZones::TOP),
            ("ᙆ ᗮ ᒻ ᐞ ᔆ ᒡ ᒢ ᓑ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Carian",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Cari"); value }),
        hint_top_to_bottom: false,
        std_chars: "𐊫 𐋉",
        blues: &[
            ("𐊧 𐊫 𐊬 𐊭 𐊱 𐊺 𐊼 𐊿", BlueZones::TOP),
            ("𐊣 𐊧 𐊷 𐋀 𐊫 𐊸 𐋉", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Cherokee",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Cher"); value }),
        hint_top_to_bottom: false,
        std_chars: "Ꭴ Ꮕ ꮕ",
        blues: &[
            ("Ꮖ Ꮋ Ꭼ Ꮓ Ꭴ Ꮳ Ꭶ Ꮥ", BlueZones::TOP),
            ("Ꮖ Ꮋ Ꭼ Ꮓ Ꭴ Ꮳ Ꭶ Ꮥ", BlueZones::NONE),
            ("ꮒ ꮤ ꮶ ꭴ ꭾ ꮗ ꮝ ꮿ", BlueZones::TOP),
            ("ꮖ ꭼ ꮓ ꮠ ꮳ ꭶ ꮥ ꮻ", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("ꮖ ꭼ ꮓ ꮠ ꮳ ꭶ ꮥ ꮻ", BlueZones::NONE),
            ("ᏸ ꮐ ꭹ ꭻ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Coptic",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Copt"); value }),
        hint_top_to_bottom: false,
        std_chars: "Ⲟ ⲟ",
        blues: &[
            ("Ⲍ Ⲏ Ⲡ Ⳟ Ⲟ Ⲑ Ⲥ Ⳋ", BlueZones::TOP),
            ("Ⳑ Ⳙ Ⳟ Ⲏ Ⲟ Ⲑ Ⳝ Ⲱ", BlueZones::NONE),
            ("ⲍ ⲏ ⲡ ⳟ ⲟ ⲑ ⲥ ⳋ", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("ⳑ ⳙ ⳟ ⲏ ⲟ ⲑ ⳝ Ⳓ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Cypriot",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Cprt"); value }),
        hint_top_to_bottom: false,
        std_chars: "𐠅 𐠣",
        blues: &[
            ("𐠍 𐠙 𐠳 𐠱 𐠅 𐠓 𐠣 𐠦", BlueZones::TOP),
            ("𐠃 𐠊 𐠛 𐠣 𐠳 𐠵 𐠐", BlueZones::NONE),
            ("𐠈 𐠏 𐠖", BlueZones::TOP),
            ("𐠈 𐠏 𐠖", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Cyrillic",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Cyrl"); value }),
        hint_top_to_bottom: false,
        std_chars: "о О",
        blues: &[
            ("Б В Е П З О С Э", BlueZones::TOP),
            ("Б В Е Ш З О С Э", BlueZones::NONE),
            ("х п н ш е з о с", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("х п н ш е з о с", BlueZones::NONE),
            ("р у ф", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Devanagari",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Deva"); value }),
        hint_top_to_bottom: true,
        std_chars: "ठ व ट",
        blues: &[
            ("ई ऐ ओ औ ि ी ो ौ", BlueZones::TOP),
            ("क म अ आ थ ध भ श", BlueZones::TOP),
            ("क न म उ छ ट ठ ड", ({ let Ok(explicit_value) = ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::NEUTRAL); explicit_value }).union(BlueZones::X_HEIGHT); explicit_value })),
            ("क न म उ छ ट ठ ड", BlueZones::NONE),
            ("ु ृ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Deseret",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Dsrt"); value }),
        hint_top_to_bottom: false,
        std_chars: "𐐄 𐐬",
        blues: &[
            ("𐐂 𐐄 𐐋 𐐗 𐐑", BlueZones::TOP),
            ("𐐀 𐐂 𐐄 𐐗 𐐛", BlueZones::NONE),
            ("𐐪 𐐬 𐐳 𐐿 𐐹", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("𐐨 𐐪 𐐬 𐐿 𐑃", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Ethiopic",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Ethi"); value }),
        hint_top_to_bottom: false,
        std_chars: "ዐ",
        blues: &[
            ("ሀ ሃ ዘ ፐ ማ በ ዋ ዐ", BlueZones::TOP),
            ("ለ ሐ በ ዘ ሀ ሪ ዐ ጨ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Georgian (Mkhedruli)",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Geor"); value }),
        hint_top_to_bottom: false,
        std_chars: "ი ე ა Ჿ",
        blues: &[
            ("გ დ ე ვ თ ი ო ღ", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("ა ზ მ ს შ ძ ხ პ", BlueZones::NONE),
            ("ს ხ ქ ზ მ შ ჩ წ", BlueZones::TOP),
            ("ე ვ ჟ ტ უ ფ ქ ყ", BlueZones::NONE),
            ("Ნ Ჟ Ჳ Ჸ Გ Ე Ო Ჴ", BlueZones::TOP),
            ("Ი Ჲ Ო Ჩ Მ Შ Ჯ Ჽ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Georgian (Khutsuri)",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Geok"); value }),
        hint_top_to_bottom: false,
        std_chars: "Ⴖ Ⴑ ⴙ",
        blues: &[
            ("Ⴑ Ⴇ Ⴙ Ⴜ Ⴄ Ⴅ Ⴓ Ⴚ", BlueZones::TOP),
            ("Ⴄ Ⴅ Ⴇ Ⴈ Ⴆ Ⴑ Ⴊ Ⴋ", BlueZones::NONE),
            ("ⴁ ⴗ ⴂ ⴄ ⴅ ⴇ ⴔ ⴖ", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("ⴈ ⴌ ⴖ ⴎ ⴃ ⴆ ⴋ ⴢ", BlueZones::NONE),
            ("ⴐ ⴑ ⴓ ⴕ ⴙ ⴛ ⴡ ⴣ", BlueZones::TOP),
            ("ⴄ ⴅ ⴔ ⴕ ⴁ ⴂ ⴘ ⴝ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Glagolitic",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Glag"); value }),
        hint_top_to_bottom: false,
        std_chars: "Ⱅ ⱅ",
        blues: &[
            ("Ⰵ Ⱄ Ⱚ Ⰴ Ⰲ Ⰺ Ⱛ Ⰻ", BlueZones::TOP),
            ("Ⰵ Ⰴ Ⰲ Ⱚ Ⱎ Ⱑ Ⰺ Ⱄ", BlueZones::NONE),
            ("ⰵ ⱄ ⱚ ⰴ ⰲ ⰺ ⱛ ⰻ", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("ⰵ ⰴ ⰲ ⱚ ⱎ ⱑ ⰺ ⱄ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Gothic",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Goth"); value }),
        hint_top_to_bottom: true,
        std_chars: "𐌴 𐌾 𐍃",
        blues: &[
            ("𐌲 𐌶 𐍀 𐍄 𐌴 𐍃 𐍈 𐌾", BlueZones::TOP),
            ("𐌶 𐌴 𐍃 𐍈", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Greek",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Grek"); value }),
        hint_top_to_bottom: false,
        std_chars: "ο Ο",
        blues: &[
            ("Γ Β Ε Ζ Θ Ο Ω", BlueZones::TOP),
            ("Β Δ Ζ Ξ Θ Ο", BlueZones::NONE),
            ("β θ δ ζ λ ξ", BlueZones::TOP),
            ("α ε ι ο π σ τ ω", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("α ε ι ο π σ τ ω", BlueZones::NONE),
            ("β γ η μ ρ φ χ ψ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Gujarati",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Gujr"); value }),
        hint_top_to_bottom: false,
        std_chars: "ટ ૦",
        blues: &[
            ("ત ન ઋ ઌ છ ટ ર ૦", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("ખ ગ ઘ ઞ ઇ ઈ ઠ જ", BlueZones::NONE),
            ("ઈ ઊ િ ી લી શ્ચિ જિ સી", BlueZones::TOP),
            ("ુ ૃ ૄ ખુ છૃ છૄ", BlueZones::NONE),
            ("૦ ૧ ૨ ૩ ૭", BlueZones::TOP),
        ],
    },
    ScriptClass {
        name: "Gurmukhi",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Guru"); value }),
        hint_top_to_bottom: true,
        std_chars: "ਠ ਰ ੦",
        blues: &[
            ("ਇ ਈ ਉ ਏ ਓ ੳ ਿ ੀ", BlueZones::TOP),
            ("ਕ ਗ ਙ ਚ ਜ ਤ ਧ ਸ", BlueZones::TOP),
            ("ਕ ਗ ਙ ਚ ਜ ਤ ਧ ਸ", ({ let Ok(explicit_value) = ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::NEUTRAL); explicit_value }).union(BlueZones::X_HEIGHT); explicit_value })),
            ("ਅ ਏ ਓ ਗ ਜ ਠ ਰ ਸ", BlueZones::NONE),
            ("੦ ੧ ੨ ੩ ੭", BlueZones::TOP),
        ],
    },
    ScriptClass {
        name: "Hebrew",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Hebr"); value }),
        hint_top_to_bottom: false,
        std_chars: "ם",
        blues: &[
            ("ב ד ה ח ך כ ם ס", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::LONG); explicit_value })),
            ("ב ט כ ם ס צ", BlueZones::NONE),
            ("ק ך ן ף ץ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Nyiakeng Puachue Hmong",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Hmnp"); value }),
        hint_top_to_bottom: false,
        std_chars: "𞄨",
        blues: &[
            ("𞄀 𞄁 𞄈 𞄑 𞄧 𞄬", BlueZones::TOP),
            ("𞄁 𞄜 𞄠 𞄡 𞄤 𞅂", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Kayah Li",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Kali"); value }),
        hint_top_to_bottom: false,
        std_chars: "ꤍ ꤀",
        blues: &[
            ("꤅ ꤏ ꤁ ꤋ ꤀ ꤍ", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("꤈ ꤘ ꤀ ꤍ ꤢ", BlueZones::NONE),
            ("ꤖ ꤡ", BlueZones::TOP),
            ("ꤑ ꤜ ꤞ", BlueZones::NONE),
            ("ꤑ꤬ ꤜ꤭ ꤔ꤬", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Khmer",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Khmr"); value }),
        hint_top_to_bottom: false,
        std_chars: "០",
        blues: &[
            ("ខ ទ ន ឧ ឩ ា", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("ក្ក ក្ខ ក្គ ក្ថ", BlueZones::SUB_TOP),
            ("ខ ឃ ច ឋ ប ម យ ឲ", BlueZones::NONE),
            ("ត្រ រៀ ឲ្យ អឿ", BlueZones::NONE),
            ("ន្ត្រៃ ង្ខ្យ ក្បៀ ច្រៀ ន្តឿ ល្បឿ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Khmer Symbols",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Khms"); value }),
        hint_top_to_bottom: false,
        std_chars: "᧡ ᧪",
        blues: &[
            ("᧠ ᧡", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("᧶ ᧹", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Kannada",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Knda"); value }),
        hint_top_to_bottom: false,
        std_chars: "೦ ಬ",
        blues: &[
            ("ಇ ಊ ಐ ಣ ಸಾ ನಾ ದಾ ರಾ", BlueZones::TOP),
            ("ಅ ಉ ಎ ಲ ೦ ೨ ೬ ೭", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Lao",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Laoo"); value }),
        hint_top_to_bottom: false,
        std_chars: "໐",
        blues: &[
            ("າ ດ ອ ມ ລ ວ ຣ ງ", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("າ ອ ບ ຍ ຣ ຮ ວ ຢ", BlueZones::NONE),
            ("ປ ຢ ຟ ຝ", BlueZones::TOP),
            ("ໂ ໄ ໃ", BlueZones::TOP),
            ("ງ ຊ ຖ ຽ ໆ ຯ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Latin",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Latn"); value }),
        hint_top_to_bottom: false,
        std_chars: "o O 0",
        blues: &[
            ("T H E Z O C Q S", BlueZones::TOP),
            ("H E Z L O C U S", BlueZones::NONE),
            ("f i j k d b h", BlueZones::TOP),
            ("u v x z o e s c", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("n r x z o e s c", BlueZones::NONE),
            ("p q g j y", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Latin Subscript Fallback",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Latb"); value }),
        hint_top_to_bottom: false,
        std_chars: "ₒ ₀",
        blues: &[
            ("₀ ₃ ₅ ₇ ₈", BlueZones::TOP),
            ("₀ ₁ ₂ ₃ ₈", BlueZones::NONE),
            ("ᵢ ⱼ ₕ ₖ ₗ", BlueZones::TOP),
            ("ₐ ₑ ₒ ₓ ₙ ₛ ᵥ ᵤ ᵣ", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("ₐ ₑ ₒ ₓ ₙ ₛ ᵥ ᵤ ᵣ", BlueZones::NONE),
            ("ᵦ ᵧ ᵨ ᵩ ₚ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Latin Superscript Fallback",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Latp"); value }),
        hint_top_to_bottom: false,
        std_chars: "ᵒ ᴼ ⁰",
        blues: &[
            ("⁰ ³ ⁵ ⁷ ᵀ ᴴ ᴱ ᴼ", BlueZones::TOP),
            ("⁰ ¹ ² ³ ᴱ ᴸ ᴼ ᵁ", BlueZones::NONE),
            ("ᵇ ᵈ ᵏ ʰ ʲ ᶠ ⁱ", BlueZones::TOP),
            ("ᵉ ᵒ ʳ ˢ ˣ ᶜ ᶻ", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("ᵉ ᵒ ʳ ˢ ˣ ᶜ ᶻ", BlueZones::NONE),
            ("ᵖ ʸ ᵍ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Lisu",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Lisu"); value }),
        hint_top_to_bottom: false,
        std_chars: "ꓳ",
        blues: &[
            ("ꓡ ꓧ ꓱ ꓶ ꓩ ꓚ ꓵ ꓳ", BlueZones::TOP),
            ("ꓕ ꓜ ꓞ ꓡ ꓛ ꓢ ꓳ ꓴ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Malayalam",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Mlym"); value }),
        hint_top_to_bottom: false,
        std_chars: "ഠ റ",
        blues: &[
            ("ഒ ട ഠ റ ച പ ച്ച പ്പ", BlueZones::TOP),
            ("ട ഠ ധ ശ ഘ ച ഥ ല", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Medefaidrin",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Medf"); value }),
        hint_top_to_bottom: false,
        std_chars: "𖹡 𖹛 𖹯",
        blues: &[
            ("𖹀 𖹁 𖹂 𖹃 𖹏 𖹚 𖹟", BlueZones::TOP),
            ("𖹀 𖹁 𖹂 𖹃 𖹏 𖹚 𖹒 𖹓", BlueZones::NONE),
            ("𖹤 𖹬 𖹧 𖹴 𖹶 𖹾", BlueZones::TOP),
            ("𖹠 𖹡 𖹢 𖹹 𖹳 𖹮", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("𖹠 𖹡 𖹢 𖹳 𖹭 𖹽", BlueZones::NONE),
            ("𖹥 𖹨 𖹩", BlueZones::NONE),
            ("𖺀 𖺅 𖺈 𖺄 𖺍", BlueZones::TOP),
        ],
    },
    ScriptClass {
        name: "Mongolian",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Mong"); value }),
        hint_top_to_bottom: true,
        std_chars: "ᡂ ᠪ",
        blues: &[
            ("ᠳ ᠴ ᠶ ᠽ ᡂ ᡊ \u{200d}ᡡ\u{200d} \u{200d}ᡳ\u{200d}", BlueZones::TOP),
            ("ᡃ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Myanmar",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Mymr"); value }),
        hint_top_to_bottom: false,
        std_chars: "ဝ င ဂ",
        blues: &[
            ("ခ ဂ င ဒ ဝ ၥ ၊ ။", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("င ဎ ဒ ပ ဗ ဝ ၊ ။", BlueZones::NONE),
            ("ဩ ြ ၍ ၏ ၆ ါ ိ", BlueZones::TOP),
            ("ဉ ည ဥ ဩ ဨ ၂ ၅ ၉", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "N'Ko",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Nkoo"); value }),
        hint_top_to_bottom: false,
        std_chars: "ߋ ߀",
        blues: &[
            ("ߐ ߉ ߒ ߟ ߖ ߜ ߠ ߥ", BlueZones::TOP),
            ("߀ ߘ ߡ ߠ ߥ", BlueZones::NONE),
            ("ߏ ߛ ߋ", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("ߎ ߏ ߛ ߋ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "no script",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"None"); value }),
        hint_top_to_bottom: false,
        std_chars: "",
        blues: &[],
    },
    ScriptClass {
        name: "Ol Chiki",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Olck"); value }),
        hint_top_to_bottom: false,
        std_chars: "ᱛ",
        blues: &[
            ("ᱛ ᱜ ᱝ ᱡ ᱢ ᱥ", BlueZones::TOP),
            ("ᱛ ᱜ ᱝ ᱡ ᱢ ᱥ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Old Turkic",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Orkh"); value }),
        hint_top_to_bottom: false,
        std_chars: "𐰗",
        blues: &[
            ("𐰗 𐰘 𐰧", BlueZones::TOP),
            ("𐰉 𐰗 𐰦 𐰧", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Osage",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Osge"); value }),
        hint_top_to_bottom: false,
        std_chars: "𐓂 𐓪",
        blues: &[
            ("𐒾 𐓍 𐓒 𐓓 𐒻 𐓂 𐒵 𐓆", BlueZones::TOP),
            ("𐒰 𐓍 𐓂 𐒿 𐓎 𐒹", BlueZones::NONE),
            ("𐒼 𐒽 𐒾", BlueZones::NONE),
            ("𐓵 𐓶 𐓺 𐓻 𐓝 𐓣 𐓪 𐓮", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("𐓘 𐓚 𐓣 𐓵 𐓡 𐓧 𐓪 𐓶", BlueZones::NONE),
            ("𐓤 𐓦 𐓸 𐓹 𐓛", BlueZones::TOP),
            ("𐓤 𐓥 𐓦", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Osmanya",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Osma"); value }),
        hint_top_to_bottom: false,
        std_chars: "𐒆 𐒠",
        blues: &[
            ("𐒆 𐒉 𐒐 𐒒 𐒘 𐒛 𐒠 𐒣", BlueZones::TOP),
            ("𐒀 𐒂 𐒆 𐒈 𐒊 𐒒 𐒠 𐒩", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Hanifi Rohingya",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Rohg"); value }),
        hint_top_to_bottom: false,
        std_chars: "𐴰",
        blues: &[
            ("𐴃 𐴀 𐴆 𐴖 𐴕", BlueZones::TOP),
            ("𐴔 𐴖 𐴕 𐴑 𐴐", BlueZones::NONE),
            ("ـ", BlueZones::NEUTRAL),
        ],
    },
    ScriptClass {
        name: "Saurashtra",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Saur"); value }),
        hint_top_to_bottom: false,
        std_chars: "ꢝ ꣐",
        blues: &[
            ("ꢜ ꢞ ꢳ ꢂ ꢖ ꢒ ꢝ ꢛ", BlueZones::TOP),
            ("ꢂ ꢨ ꢺ ꢤ ꢎ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Shavian",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Shaw"); value }),
        hint_top_to_bottom: false,
        std_chars: "𐑴",
        blues: &[
            ("𐑕 𐑙", BlueZones::TOP),
            ("𐑔 𐑖 𐑗 𐑹 𐑻", BlueZones::NONE),
            ("𐑟 𐑣", BlueZones::NONE),
            ("𐑱 𐑲 𐑳 𐑴 𐑸 𐑺 𐑼", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("𐑴 𐑻 𐑹", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Sinhala",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Sinh"); value }),
        hint_top_to_bottom: false,
        std_chars: "ට",
        blues: &[
            ("ඉ ක ඝ ඳ ප ය ල ෆ", BlueZones::TOP),
            ("එ ඔ ඝ ජ ට ථ ධ ර", BlueZones::NONE),
            ("ද ඳ උ ල තූ තු බු දු", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Sundanese",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Sund"); value }),
        hint_top_to_bottom: false,
        std_chars: "᮰",
        blues: &[
            ("ᮋ ᮞ ᮮ ᮽ ᮰ ᮈ", BlueZones::TOP),
            ("ᮄ ᮔ ᮕ ᮗ ᮰ ᮆ ᮈ ᮉ", BlueZones::NONE),
            ("ᮼ ᳄", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Tamil",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Taml"); value }),
        hint_top_to_bottom: false,
        std_chars: "௦",
        blues: &[
            ("உ ஒ ஓ ற ஈ க ங ச", BlueZones::TOP),
            ("க ச ல ஶ உ ங ட ப", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Tai Viet",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Tavt"); value }),
        hint_top_to_bottom: false,
        std_chars: "ꪒ ꪫ",
        blues: &[
            ("ꪆ ꪔ ꪒ ꪖ ꪫ", BlueZones::TOP),
            ("ꪉ ꪫ ꪮ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Telugu",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Telu"); value }),
        hint_top_to_bottom: false,
        std_chars: "౦ ౧",
        blues: &[
            ("ఇ ఌ ఙ ఞ ణ ఱ ౯", BlueZones::TOP),
            ("అ క చ ర ఽ ౨ ౬", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Tifinagh",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Tfng"); value }),
        hint_top_to_bottom: false,
        std_chars: "ⵔ",
        blues: &[
            ("ⵔ ⵙ ⵛ ⵞ ⴵ ⴼ ⴹ ⵎ", BlueZones::TOP),
            ("ⵔ ⵙ ⵛ ⵞ ⴵ ⴼ ⴹ ⵎ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Thai",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Thai"); value }),
        hint_top_to_bottom: false,
        std_chars: "า ๅ ๐",
        blues: &[
            ("บ เ แ อ ก า", ({ let Ok(explicit_value) = BlueZones::TOP.union(BlueZones::X_HEIGHT); explicit_value })),
            ("บ ป ษ ฯ อ ย ฮ", BlueZones::NONE),
            ("ป ฝ ฟ", BlueZones::TOP),
            ("โ ใ ไ", BlueZones::TOP),
            ("ฎ ฏ ฤ ฦ", BlueZones::NONE),
            ("ญ ฐ", BlueZones::NONE),
            ("๐ ๑ ๓", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Vai",
        group: ScriptGroup::Default,
        tag: ({ let Ok(value) = Tag::new(b"Vaii"); value }),
        hint_top_to_bottom: false,
        std_chars: "ꘓ ꖜ ꖴ",
        blues: &[
            ("ꗍ ꘖ ꘙ ꘜ ꖜ ꖝ ꔅ ꕢ", BlueZones::TOP),
            ("ꗍ ꘖ ꘙ ꗞ ꔅ ꕢ ꖜ ꔆ", BlueZones::NONE),
        ],
    },
    ScriptClass {
        name: "Limbu",
        group: ScriptGroup::Indic,
        tag: ({ let Ok(value) = Tag::new(b"Limb"); value }),
        hint_top_to_bottom: false,
        std_chars: "o",
        blues: &[],
    },
    ScriptClass {
        name: "Oriya",
        group: ScriptGroup::Indic,
        tag: ({ let Ok(value) = Tag::new(b"Orya"); value }),
        hint_top_to_bottom: false,
        std_chars: "o",
        blues: &[],
    },
    ScriptClass {
        name: "Syloti Nagri",
        group: ScriptGroup::Indic,
        tag: ({ let Ok(value) = Tag::new(b"Sylo"); value }),
        hint_top_to_bottom: false,
        std_chars: "o",
        blues: &[],
    },
    ScriptClass {
        name: "Tibetan",
        group: ScriptGroup::Indic,
        tag: ({ let Ok(value) = Tag::new(b"Tibt"); value }),
        hint_top_to_bottom: false,
        std_chars: "o",
        blues: &[],
    },
    ScriptClass {
        name: "CJKV ideographs",
        group: ScriptGroup::Cjk,
        tag: ({ let Ok(value) = Tag::new(b"Hani"); value }),
        hint_top_to_bottom: false,
        std_chars: "田 囗",
        blues: &[
            ("他 们 你 來 們 到 和 地 对 對 就 席 我 时 時 會 来 為 能 舰 說 说 这 這 齊 | 军 同 已 愿 既 星 是 景 民 照 现 現 理 用 置 要 軍 那 配 里 開 雷 露 面 顾", BlueZones::TOP),
            ("个 为 人 他 以 们 你 來 個 們 到 和 大 对 對 就 我 时 時 有 来 為 要 說 说 | 主 些 因 它 想 意 理 生 當 看 着 置 者 自 著 裡 过 还 进 進 過 道 還 里 面", BlueZones::NONE),
            (" 些 们 你 來 們 到 和 地 她 将 將 就 年 得 情 最 样 樣 理 能 說 说 这 這 通 | 即 吗 吧 听 呢 品 响 嗎 师 師 收 断 斷 明 眼 間 间 际 陈 限 除 陳 随 際 隨", BlueZones::HORIZONTAL),
            ("事 前 學 将 將 情 想 或 政 斯 新 样 樣 民 沒 没 然 特 现 現 球 第 經 谁 起 | 例 別 别 制 动 動 吗 嗎 增 指 明 朝 期 构 物 确 种 調 调 費 费 那 都 間 间", ({ let Ok(explicit_value) = BlueZones::HORIZONTAL.union(BlueZones::RIGHT); explicit_value })),
        ],
    },
];

impl ScriptClass {
    pub const ADLM: &'static Self = &SCRIPT_CLASSES[0];
    pub const ARAB: &'static Self = &SCRIPT_CLASSES[1];
    pub const ARMN: &'static Self = &SCRIPT_CLASSES[2];
    pub const AVST: &'static Self = &SCRIPT_CLASSES[3];
    pub const BAMU: &'static Self = &SCRIPT_CLASSES[4];
    pub const BENG: &'static Self = &SCRIPT_CLASSES[5];
    pub const BUHD: &'static Self = &SCRIPT_CLASSES[6];
    pub const CAKM: &'static Self = &SCRIPT_CLASSES[7];
    pub const CANS: &'static Self = &SCRIPT_CLASSES[8];
    pub const CARI: &'static Self = &SCRIPT_CLASSES[9];
    pub const CHER: &'static Self = &SCRIPT_CLASSES[10];
    pub const COPT: &'static Self = &SCRIPT_CLASSES[11];
    pub const CPRT: &'static Self = &SCRIPT_CLASSES[12];
    pub const CYRL: &'static Self = &SCRIPT_CLASSES[13];
    pub const DEVA: &'static Self = &SCRIPT_CLASSES[14];
    pub const DSRT: &'static Self = &SCRIPT_CLASSES[15];
    pub const ETHI: &'static Self = &SCRIPT_CLASSES[16];
    pub const GEOR: &'static Self = &SCRIPT_CLASSES[17];
    pub const GEOK: &'static Self = &SCRIPT_CLASSES[18];
    pub const GLAG: &'static Self = &SCRIPT_CLASSES[19];
    pub const GOTH: &'static Self = &SCRIPT_CLASSES[20];
    pub const GREK: &'static Self = &SCRIPT_CLASSES[21];
    pub const GUJR: &'static Self = &SCRIPT_CLASSES[22];
    pub const GURU: &'static Self = &SCRIPT_CLASSES[23];
    pub const HEBR: &'static Self = &SCRIPT_CLASSES[24];
    pub const HMNP: &'static Self = &SCRIPT_CLASSES[25];
    pub const KALI: &'static Self = &SCRIPT_CLASSES[26];
    pub const KHMR: &'static Self = &SCRIPT_CLASSES[27];
    pub const KHMS: &'static Self = &SCRIPT_CLASSES[28];
    pub const KNDA: &'static Self = &SCRIPT_CLASSES[29];
    pub const LAOO: &'static Self = &SCRIPT_CLASSES[30];
    pub const LATN: &'static Self = &SCRIPT_CLASSES[31];
    pub const LATB: &'static Self = &SCRIPT_CLASSES[32];
    pub const LATP: &'static Self = &SCRIPT_CLASSES[33];
    pub const LISU: &'static Self = &SCRIPT_CLASSES[34];
    pub const MLYM: &'static Self = &SCRIPT_CLASSES[35];
    pub const MEDF: &'static Self = &SCRIPT_CLASSES[36];
    pub const MONG: &'static Self = &SCRIPT_CLASSES[37];
    pub const MYMR: &'static Self = &SCRIPT_CLASSES[38];
    pub const NKOO: &'static Self = &SCRIPT_CLASSES[39];
    pub const NONE: &'static Self = &SCRIPT_CLASSES[40];
    pub const OLCK: &'static Self = &SCRIPT_CLASSES[41];
    pub const ORKH: &'static Self = &SCRIPT_CLASSES[42];
    pub const OSGE: &'static Self = &SCRIPT_CLASSES[43];
    pub const OSMA: &'static Self = &SCRIPT_CLASSES[44];
    pub const ROHG: &'static Self = &SCRIPT_CLASSES[45];
    pub const SAUR: &'static Self = &SCRIPT_CLASSES[46];
    pub const SHAW: &'static Self = &SCRIPT_CLASSES[47];
    pub const SINH: &'static Self = &SCRIPT_CLASSES[48];
    pub const SUND: &'static Self = &SCRIPT_CLASSES[49];
    pub const TAML: &'static Self = &SCRIPT_CLASSES[50];
    pub const TAVT: &'static Self = &SCRIPT_CLASSES[51];
    pub const TELU: &'static Self = &SCRIPT_CLASSES[52];
    pub const TFNG: &'static Self = &SCRIPT_CLASSES[53];
    pub const THAI: &'static Self = &SCRIPT_CLASSES[54];
    pub const VAII: &'static Self = &SCRIPT_CLASSES[55];
    pub const LIMB: &'static Self = &SCRIPT_CLASSES[56];
    pub const ORYA: &'static Self = &SCRIPT_CLASSES[57];
    pub const SYLO: &'static Self = &SCRIPT_CLASSES[58];
    pub const TIBT: &'static Self = &SCRIPT_CLASSES[59];
    pub const HANI: &'static Self = &SCRIPT_CLASSES[60];
}

#[rustfmt::skip]
pub const STYLE_CLASSES: &[StyleClass] = &[
    StyleClass { name: "Adlam", index: 0, script: &SCRIPT_CLASSES[0], feature: None },
    StyleClass { name: "Arabic", index: 1, script: &SCRIPT_CLASSES[1], feature: None },
    StyleClass { name: "Armenian", index: 2, script: &SCRIPT_CLASSES[2], feature: None },
    StyleClass { name: "Avestan", index: 3, script: &SCRIPT_CLASSES[3], feature: None },
    StyleClass { name: "Bamum", index: 4, script: &SCRIPT_CLASSES[4], feature: None },
    StyleClass { name: "Bengali", index: 5, script: &SCRIPT_CLASSES[5], feature: None },
    StyleClass { name: "Buhid", index: 6, script: &SCRIPT_CLASSES[6], feature: None },
    StyleClass { name: "Chakma", index: 7, script: &SCRIPT_CLASSES[7], feature: None },
    StyleClass { name: "Canadian Syllabics", index: 8, script: &SCRIPT_CLASSES[8], feature: None },
    StyleClass { name: "Carian", index: 9, script: &SCRIPT_CLASSES[9], feature: None },
    StyleClass { name: "Cherokee", index: 10, script: &SCRIPT_CLASSES[10], feature: None },
    StyleClass { name: "Coptic", index: 11, script: &SCRIPT_CLASSES[11], feature: None },
    StyleClass { name: "Cypriot", index: 12, script: &SCRIPT_CLASSES[12], feature: None },
    StyleClass { name: "Cyrillic petite capitals from capitals", index: 13, script: &SCRIPT_CLASSES[13], feature: Some({ let Ok(value) = Tag::new(b"c2cp"); value }) },
    StyleClass { name: "Cyrillic small capitals from capitals", index: 14, script: &SCRIPT_CLASSES[13], feature: Some({ let Ok(value) = Tag::new(b"c2sc"); value }) },
    StyleClass { name: "Cyrillic ordinals", index: 15, script: &SCRIPT_CLASSES[13], feature: Some({ let Ok(value) = Tag::new(b"ordn"); value }) },
    StyleClass { name: "Cyrillic petite capitals", index: 16, script: &SCRIPT_CLASSES[13], feature: Some({ let Ok(value) = Tag::new(b"pcap"); value }) },
    StyleClass { name: "Cyrillic ruby", index: 17, script: &SCRIPT_CLASSES[13], feature: Some({ let Ok(value) = Tag::new(b"ruby"); value }) },
    StyleClass { name: "Cyrillic scientific inferiors", index: 18, script: &SCRIPT_CLASSES[13], feature: Some({ let Ok(value) = Tag::new(b"sinf"); value }) },
    StyleClass { name: "Cyrillic small capitals", index: 19, script: &SCRIPT_CLASSES[13], feature: Some({ let Ok(value) = Tag::new(b"smcp"); value }) },
    StyleClass { name: "Cyrillic subscript", index: 20, script: &SCRIPT_CLASSES[13], feature: Some({ let Ok(value) = Tag::new(b"subs"); value }) },
    StyleClass { name: "Cyrillic superscript", index: 21, script: &SCRIPT_CLASSES[13], feature: Some({ let Ok(value) = Tag::new(b"sups"); value }) },
    StyleClass { name: "Cyrillic titling", index: 22, script: &SCRIPT_CLASSES[13], feature: Some({ let Ok(value) = Tag::new(b"titl"); value }) },
    StyleClass { name: "Cyrillic", index: 23, script: &SCRIPT_CLASSES[13], feature: None },
    StyleClass { name: "Devanagari", index: 24, script: &SCRIPT_CLASSES[14], feature: None },
    StyleClass { name: "Deseret", index: 25, script: &SCRIPT_CLASSES[15], feature: None },
    StyleClass { name: "Ethiopic", index: 26, script: &SCRIPT_CLASSES[16], feature: None },
    StyleClass { name: "Georgian (Mkhedruli)", index: 27, script: &SCRIPT_CLASSES[17], feature: None },
    StyleClass { name: "Georgian (Khutsuri)", index: 28, script: &SCRIPT_CLASSES[18], feature: None },
    StyleClass { name: "Glagolitic", index: 29, script: &SCRIPT_CLASSES[19], feature: None },
    StyleClass { name: "Gothic", index: 30, script: &SCRIPT_CLASSES[20], feature: None },
    StyleClass { name: "Greek petite capitals from capitals", index: 31, script: &SCRIPT_CLASSES[21], feature: Some({ let Ok(value) = Tag::new(b"c2cp"); value }) },
    StyleClass { name: "Greek small capitals from capitals", index: 32, script: &SCRIPT_CLASSES[21], feature: Some({ let Ok(value) = Tag::new(b"c2sc"); value }) },
    StyleClass { name: "Greek ordinals", index: 33, script: &SCRIPT_CLASSES[21], feature: Some({ let Ok(value) = Tag::new(b"ordn"); value }) },
    StyleClass { name: "Greek petite capitals", index: 34, script: &SCRIPT_CLASSES[21], feature: Some({ let Ok(value) = Tag::new(b"pcap"); value }) },
    StyleClass { name: "Greek ruby", index: 35, script: &SCRIPT_CLASSES[21], feature: Some({ let Ok(value) = Tag::new(b"ruby"); value }) },
    StyleClass { name: "Greek scientific inferiors", index: 36, script: &SCRIPT_CLASSES[21], feature: Some({ let Ok(value) = Tag::new(b"sinf"); value }) },
    StyleClass { name: "Greek small capitals", index: 37, script: &SCRIPT_CLASSES[21], feature: Some({ let Ok(value) = Tag::new(b"smcp"); value }) },
    StyleClass { name: "Greek subscript", index: 38, script: &SCRIPT_CLASSES[21], feature: Some({ let Ok(value) = Tag::new(b"subs"); value }) },
    StyleClass { name: "Greek superscript", index: 39, script: &SCRIPT_CLASSES[21], feature: Some({ let Ok(value) = Tag::new(b"sups"); value }) },
    StyleClass { name: "Greek titling", index: 40, script: &SCRIPT_CLASSES[21], feature: Some({ let Ok(value) = Tag::new(b"titl"); value }) },
    StyleClass { name: "Greek", index: 41, script: &SCRIPT_CLASSES[21], feature: None },
    StyleClass { name: "Gujarati", index: 42, script: &SCRIPT_CLASSES[22], feature: None },
    StyleClass { name: "Gurmukhi", index: 43, script: &SCRIPT_CLASSES[23], feature: None },
    StyleClass { name: "Hebrew", index: 44, script: &SCRIPT_CLASSES[24], feature: None },
    StyleClass { name: "Nyiakeng Puachue Hmong", index: 45, script: &SCRIPT_CLASSES[25], feature: None },
    StyleClass { name: "Kayah Li", index: 46, script: &SCRIPT_CLASSES[26], feature: None },
    StyleClass { name: "Khmer", index: 47, script: &SCRIPT_CLASSES[27], feature: None },
    StyleClass { name: "Khmer Symbols", index: 48, script: &SCRIPT_CLASSES[28], feature: None },
    StyleClass { name: "Kannada", index: 49, script: &SCRIPT_CLASSES[29], feature: None },
    StyleClass { name: "Lao", index: 50, script: &SCRIPT_CLASSES[30], feature: None },
    StyleClass { name: "Latin petite capitals from capitals", index: 51, script: &SCRIPT_CLASSES[31], feature: Some({ let Ok(value) = Tag::new(b"c2cp"); value }) },
    StyleClass { name: "Latin small capitals from capitals", index: 52, script: &SCRIPT_CLASSES[31], feature: Some({ let Ok(value) = Tag::new(b"c2sc"); value }) },
    StyleClass { name: "Latin ordinals", index: 53, script: &SCRIPT_CLASSES[31], feature: Some({ let Ok(value) = Tag::new(b"ordn"); value }) },
    StyleClass { name: "Latin petite capitals", index: 54, script: &SCRIPT_CLASSES[31], feature: Some({ let Ok(value) = Tag::new(b"pcap"); value }) },
    StyleClass { name: "Latin ruby", index: 55, script: &SCRIPT_CLASSES[31], feature: Some({ let Ok(value) = Tag::new(b"ruby"); value }) },
    StyleClass { name: "Latin scientific inferiors", index: 56, script: &SCRIPT_CLASSES[31], feature: Some({ let Ok(value) = Tag::new(b"sinf"); value }) },
    StyleClass { name: "Latin small capitals", index: 57, script: &SCRIPT_CLASSES[31], feature: Some({ let Ok(value) = Tag::new(b"smcp"); value }) },
    StyleClass { name: "Latin subscript", index: 58, script: &SCRIPT_CLASSES[31], feature: Some({ let Ok(value) = Tag::new(b"subs"); value }) },
    StyleClass { name: "Latin superscript", index: 59, script: &SCRIPT_CLASSES[31], feature: Some({ let Ok(value) = Tag::new(b"sups"); value }) },
    StyleClass { name: "Latin titling", index: 60, script: &SCRIPT_CLASSES[31], feature: Some({ let Ok(value) = Tag::new(b"titl"); value }) },
    StyleClass { name: "Latin", index: 61, script: &SCRIPT_CLASSES[31], feature: None },
    StyleClass { name: "Latin Subscript Fallback", index: 62, script: &SCRIPT_CLASSES[32], feature: None },
    StyleClass { name: "Latin Superscript Fallback", index: 63, script: &SCRIPT_CLASSES[33], feature: None },
    StyleClass { name: "Lisu", index: 64, script: &SCRIPT_CLASSES[34], feature: None },
    StyleClass { name: "Malayalam", index: 65, script: &SCRIPT_CLASSES[35], feature: None },
    StyleClass { name: "Medefaidrin", index: 66, script: &SCRIPT_CLASSES[36], feature: None },
    StyleClass { name: "Mongolian", index: 67, script: &SCRIPT_CLASSES[37], feature: None },
    StyleClass { name: "Myanmar", index: 68, script: &SCRIPT_CLASSES[38], feature: None },
    StyleClass { name: "N'Ko", index: 69, script: &SCRIPT_CLASSES[39], feature: None },
    StyleClass { name: "no script", index: 70, script: &SCRIPT_CLASSES[40], feature: None },
    StyleClass { name: "Ol Chiki", index: 71, script: &SCRIPT_CLASSES[41], feature: None },
    StyleClass { name: "Old Turkic", index: 72, script: &SCRIPT_CLASSES[42], feature: None },
    StyleClass { name: "Osage", index: 73, script: &SCRIPT_CLASSES[43], feature: None },
    StyleClass { name: "Osmanya", index: 74, script: &SCRIPT_CLASSES[44], feature: None },
    StyleClass { name: "Hanifi Rohingya", index: 75, script: &SCRIPT_CLASSES[45], feature: None },
    StyleClass { name: "Saurashtra", index: 76, script: &SCRIPT_CLASSES[46], feature: None },
    StyleClass { name: "Shavian", index: 77, script: &SCRIPT_CLASSES[47], feature: None },
    StyleClass { name: "Sinhala", index: 78, script: &SCRIPT_CLASSES[48], feature: None },
    StyleClass { name: "Sundanese", index: 79, script: &SCRIPT_CLASSES[49], feature: None },
    StyleClass { name: "Tamil", index: 80, script: &SCRIPT_CLASSES[50], feature: None },
    StyleClass { name: "Tai Viet", index: 81, script: &SCRIPT_CLASSES[51], feature: None },
    StyleClass { name: "Telugu", index: 82, script: &SCRIPT_CLASSES[52], feature: None },
    StyleClass { name: "Tifinagh", index: 83, script: &SCRIPT_CLASSES[53], feature: None },
    StyleClass { name: "Thai", index: 84, script: &SCRIPT_CLASSES[54], feature: None },
    StyleClass { name: "Vai", index: 85, script: &SCRIPT_CLASSES[55], feature: None },
    StyleClass { name: "Limbu", index: 86, script: &SCRIPT_CLASSES[56], feature: None },
    StyleClass { name: "Oriya", index: 87, script: &SCRIPT_CLASSES[57], feature: None },
    StyleClass { name: "Syloti Nagri", index: 88, script: &SCRIPT_CLASSES[58], feature: None },
    StyleClass { name: "Tibetan", index: 89, script: &SCRIPT_CLASSES[59], feature: None },
    StyleClass { name: "CJKV ideographs", index: 90, script: &SCRIPT_CLASSES[60], feature: None },
];

impl StyleClass {
    pub const ADLM: &'static Self = &STYLE_CLASSES[0];
    pub const ARAB: &'static Self = &STYLE_CLASSES[1];
    pub const ARMN: &'static Self = &STYLE_CLASSES[2];
    pub const AVST: &'static Self = &STYLE_CLASSES[3];
    pub const BAMU: &'static Self = &STYLE_CLASSES[4];
    pub const BENG: &'static Self = &STYLE_CLASSES[5];
    pub const BUHD: &'static Self = &STYLE_CLASSES[6];
    pub const CAKM: &'static Self = &STYLE_CLASSES[7];
    pub const CANS: &'static Self = &STYLE_CLASSES[8];
    pub const CARI: &'static Self = &STYLE_CLASSES[9];
    pub const CHER: &'static Self = &STYLE_CLASSES[10];
    pub const COPT: &'static Self = &STYLE_CLASSES[11];
    pub const CPRT: &'static Self = &STYLE_CLASSES[12];
    pub const CYRL_C2CP: &'static Self = &STYLE_CLASSES[13];
    pub const CYRL_C2SC: &'static Self = &STYLE_CLASSES[14];
    pub const CYRL_ORDN: &'static Self = &STYLE_CLASSES[15];
    pub const CYRL_PCAP: &'static Self = &STYLE_CLASSES[16];
    pub const CYRL_RUBY: &'static Self = &STYLE_CLASSES[17];
    pub const CYRL_SINF: &'static Self = &STYLE_CLASSES[18];
    pub const CYRL_SMCP: &'static Self = &STYLE_CLASSES[19];
    pub const CYRL_SUBS: &'static Self = &STYLE_CLASSES[20];
    pub const CYRL_SUPS: &'static Self = &STYLE_CLASSES[21];
    pub const CYRL_TITL: &'static Self = &STYLE_CLASSES[22];
    pub const CYRL: &'static Self = &STYLE_CLASSES[23];
    pub const DEVA: &'static Self = &STYLE_CLASSES[24];
    pub const DSRT: &'static Self = &STYLE_CLASSES[25];
    pub const ETHI: &'static Self = &STYLE_CLASSES[26];
    pub const GEOR: &'static Self = &STYLE_CLASSES[27];
    pub const GEOK: &'static Self = &STYLE_CLASSES[28];
    pub const GLAG: &'static Self = &STYLE_CLASSES[29];
    pub const GOTH: &'static Self = &STYLE_CLASSES[30];
    pub const GREK_C2CP: &'static Self = &STYLE_CLASSES[31];
    pub const GREK_C2SC: &'static Self = &STYLE_CLASSES[32];
    pub const GREK_ORDN: &'static Self = &STYLE_CLASSES[33];
    pub const GREK_PCAP: &'static Self = &STYLE_CLASSES[34];
    pub const GREK_RUBY: &'static Self = &STYLE_CLASSES[35];
    pub const GREK_SINF: &'static Self = &STYLE_CLASSES[36];
    pub const GREK_SMCP: &'static Self = &STYLE_CLASSES[37];
    pub const GREK_SUBS: &'static Self = &STYLE_CLASSES[38];
    pub const GREK_SUPS: &'static Self = &STYLE_CLASSES[39];
    pub const GREK_TITL: &'static Self = &STYLE_CLASSES[40];
    pub const GREK: &'static Self = &STYLE_CLASSES[41];
    pub const GUJR: &'static Self = &STYLE_CLASSES[42];
    pub const GURU: &'static Self = &STYLE_CLASSES[43];
    pub const HEBR: &'static Self = &STYLE_CLASSES[44];
    pub const HMNP: &'static Self = &STYLE_CLASSES[45];
    pub const KALI: &'static Self = &STYLE_CLASSES[46];
    pub const KHMR: &'static Self = &STYLE_CLASSES[47];
    pub const KHMS: &'static Self = &STYLE_CLASSES[48];
    pub const KNDA: &'static Self = &STYLE_CLASSES[49];
    pub const LAOO: &'static Self = &STYLE_CLASSES[50];
    pub const LATN_C2CP: &'static Self = &STYLE_CLASSES[51];
    pub const LATN_C2SC: &'static Self = &STYLE_CLASSES[52];
    pub const LATN_ORDN: &'static Self = &STYLE_CLASSES[53];
    pub const LATN_PCAP: &'static Self = &STYLE_CLASSES[54];
    pub const LATN_RUBY: &'static Self = &STYLE_CLASSES[55];
    pub const LATN_SINF: &'static Self = &STYLE_CLASSES[56];
    pub const LATN_SMCP: &'static Self = &STYLE_CLASSES[57];
    pub const LATN_SUBS: &'static Self = &STYLE_CLASSES[58];
    pub const LATN_SUPS: &'static Self = &STYLE_CLASSES[59];
    pub const LATN_TITL: &'static Self = &STYLE_CLASSES[60];
    pub const LATN: &'static Self = &STYLE_CLASSES[61];
    pub const LATB: &'static Self = &STYLE_CLASSES[62];
    pub const LATP: &'static Self = &STYLE_CLASSES[63];
    pub const LISU: &'static Self = &STYLE_CLASSES[64];
    pub const MLYM: &'static Self = &STYLE_CLASSES[65];
    pub const MEDF: &'static Self = &STYLE_CLASSES[66];
    pub const MONG: &'static Self = &STYLE_CLASSES[67];
    pub const MYMR: &'static Self = &STYLE_CLASSES[68];
    pub const NKOO: &'static Self = &STYLE_CLASSES[69];
    pub const NONE: &'static Self = &STYLE_CLASSES[70];
    pub const OLCK: &'static Self = &STYLE_CLASSES[71];
    pub const ORKH: &'static Self = &STYLE_CLASSES[72];
    pub const OSGE: &'static Self = &STYLE_CLASSES[73];
    pub const OSMA: &'static Self = &STYLE_CLASSES[74];
    pub const ROHG: &'static Self = &STYLE_CLASSES[75];
    pub const SAUR: &'static Self = &STYLE_CLASSES[76];
    pub const SHAW: &'static Self = &STYLE_CLASSES[77];
    pub const SINH: &'static Self = &STYLE_CLASSES[78];
    pub const SUND: &'static Self = &STYLE_CLASSES[79];
    pub const TAML: &'static Self = &STYLE_CLASSES[80];
    pub const TAVT: &'static Self = &STYLE_CLASSES[81];
    pub const TELU: &'static Self = &STYLE_CLASSES[82];
    pub const TFNG: &'static Self = &STYLE_CLASSES[83];
    pub const THAI: &'static Self = &STYLE_CLASSES[84];
    pub const VAII: &'static Self = &STYLE_CLASSES[85];
    pub const LIMB: &'static Self = &STYLE_CLASSES[86];
    pub const ORYA: &'static Self = &STYLE_CLASSES[87];
    pub const SYLO: &'static Self = &STYLE_CLASSES[88];
    pub const TIBT: &'static Self = &STYLE_CLASSES[89];
    pub const HANI: &'static Self = &STYLE_CLASSES[90];
}

#[rustfmt::skip]
pub(super) const STYLE_RANGES: &[StyleRange] = &[
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 32, last: 93 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 94, last: 96 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 97, last: 125 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 126, last: 126 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 127, last: 127 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 160, last: 167 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 168, last: 169 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 170, last: 170 }, 63); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 171, last: 173 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 174, last: 176 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 177, last: 177 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 178, last: 179 }, 63); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 180, last: 180 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 181, last: 183 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 184, last: 184 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 185, last: 186 }, 63); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 187, last: 187 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 188, last: 190 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 191, last: 687 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 688, last: 696 }, 63); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 697, last: 735 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 736, last: 740 }, 63); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 741, last: 879 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 880, last: 889 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 890, last: 890 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 891, last: 899 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 900, last: 901 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 902, last: 1023 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1024, last: 1154 }, 23); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 1155, last: 1161 }, 23); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1162, last: 1327 }, 23); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1328, last: 1368 }, 2); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 1369, last: 1375 }, 2); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1376, last: 1423 }, 2); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1424, last: 1424 }, 44); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 1425, last: 1471 }, 44); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1472, last: 1472 }, 44); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 1473, last: 1474 }, 44); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1475, last: 1475 }, 44); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 1476, last: 1477 }, 44); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1478, last: 1478 }, 44); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 1479, last: 1479 }, 44); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1480, last: 1535 }, 44); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 1536, last: 1541 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1542, last: 1551 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 1552, last: 1562 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1563, last: 1610 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 1611, last: 1631 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1632, last: 1647 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 1648, last: 1648 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1649, last: 1749 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 1750, last: 1756 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1757, last: 1758 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 1759, last: 1764 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1765, last: 1766 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 1767, last: 1768 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1769, last: 1769 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 1770, last: 1773 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1774, last: 1791 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 1872, last: 2047 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2208, last: 2258 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2259, last: 2303 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2304, last: 2306 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2307, last: 2361 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2362, last: 2362 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2363, last: 2363 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2365, last: 2368 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2369, last: 2376 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2377, last: 2380 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2381, last: 2381 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2382, last: 2384 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2387, last: 2391 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2392, last: 2401 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2402, last: 2403 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2406, last: 2431 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2432, last: 2432 }, 5); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2433, last: 2433 }, 5); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2434, last: 2491 }, 5); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2492, last: 2492 }, 5); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2493, last: 2496 }, 5); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2497, last: 2500 }, 5); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2501, last: 2508 }, 5); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2509, last: 2509 }, 5); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2510, last: 2529 }, 5); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2530, last: 2531 }, 5); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2532, last: 2557 }, 5); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2558, last: 2558 }, 5); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2559, last: 2559 }, 5); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2560, last: 2560 }, 43); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2561, last: 2562 }, 43); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2563, last: 2619 }, 43); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2620, last: 2620 }, 43); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2621, last: 2624 }, 43); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2625, last: 2641 }, 43); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2642, last: 2671 }, 43); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2672, last: 2673 }, 43); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2674, last: 2676 }, 43); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2677, last: 2677 }, 43); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2678, last: 2687 }, 43); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2688, last: 2688 }, 42); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2689, last: 2690 }, 42); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2691, last: 2747 }, 42); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2748, last: 2748 }, 42); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2749, last: 2752 }, 42); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2753, last: 2760 }, 42); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2761, last: 2764 }, 42); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2765, last: 2765 }, 42); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2766, last: 2785 }, 42); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2786, last: 2787 }, 42); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2788, last: 2809 }, 42); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2810, last: 2815 }, 42); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2816, last: 2816 }, 87); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2817, last: 2818 }, 87); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2819, last: 2875 }, 87); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2876, last: 2876 }, 87); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2877, last: 2878 }, 87); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2879, last: 2879 }, 87); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2880, last: 2880 }, 87); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2881, last: 2884 }, 87); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2885, last: 2892 }, 87); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2893, last: 2902 }, 87); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2903, last: 2913 }, 87); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2914, last: 2915 }, 87); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2916, last: 2943 }, 87); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2944, last: 2945 }, 80); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 2946, last: 2946 }, 80); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 2947, last: 3007 }, 80); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3008, last: 3010 }, 80); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3011, last: 3020 }, 80); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3021, last: 3021 }, 80); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3022, last: 3071 }, 80); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3072, last: 3072 }, 82); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3073, last: 3075 }, 82); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3076, last: 3076 }, 82); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3077, last: 3133 }, 82); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3134, last: 3136 }, 82); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3137, last: 3141 }, 82); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3142, last: 3158 }, 82); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3159, last: 3169 }, 82); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3170, last: 3171 }, 82); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3172, last: 3199 }, 82); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3200, last: 3200 }, 49); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3201, last: 3201 }, 49); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3202, last: 3259 }, 49); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3260, last: 3260 }, 49); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3261, last: 3262 }, 49); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3263, last: 3263 }, 49); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3264, last: 3269 }, 49); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3270, last: 3270 }, 49); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3271, last: 3275 }, 49); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3276, last: 3277 }, 49); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3278, last: 3297 }, 49); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3298, last: 3299 }, 49); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3300, last: 3327 }, 49); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3328, last: 3329 }, 65); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3330, last: 3386 }, 65); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3387, last: 3388 }, 65); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3389, last: 3404 }, 65); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3405, last: 3406 }, 65); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3407, last: 3425 }, 65); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3426, last: 3427 }, 65); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3428, last: 3455 }, 65); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3456, last: 3529 }, 78); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3530, last: 3530 }, 78); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3531, last: 3537 }, 78); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3538, last: 3542 }, 78); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3543, last: 3583 }, 78); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3584, last: 3632 }, 84); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3633, last: 3633 }, 84); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3634, last: 3635 }, 84); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3636, last: 3642 }, 84); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3643, last: 3654 }, 84); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3655, last: 3662 }, 84); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3663, last: 3711 }, 84); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3712, last: 3760 }, 50); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3761, last: 3761 }, 50); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3762, last: 3763 }, 50); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3764, last: 3772 }, 50); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3773, last: 3783 }, 50); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3784, last: 3789 }, 50); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3790, last: 3839 }, 50); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3840, last: 3863 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3864, last: 3865 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3866, last: 3892 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3893, last: 3893 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3894, last: 3894 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3895, last: 3895 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3896, last: 3896 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3897, last: 3897 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3898, last: 3901 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3902, last: 3903 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3904, last: 3952 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3953, last: 3966 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3967, last: 3967 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3968, last: 3972 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3973, last: 3973 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3974, last: 3975 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 3976, last: 3980 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 3981, last: 4028 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4029, last: 4095 }, 89); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4096, last: 4140 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 4141, last: 4144 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4145, last: 4145 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 4146, last: 4151 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4152, last: 4153 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 4154, last: 4154 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4155, last: 4156 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 4157, last: 4158 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4159, last: 4183 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 4184, last: 4185 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4186, last: 4189 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 4190, last: 4192 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4193, last: 4208 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 4209, last: 4212 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4213, last: 4225 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 4226, last: 4226 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4227, last: 4228 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 4229, last: 4230 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4231, last: 4236 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 4237, last: 4237 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4238, last: 4255 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4256, last: 4301 }, 28); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4304, last: 4351 }, 27); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4352, last: 4607 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4608, last: 4956 }, 26); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 4957, last: 4959 }, 26); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 4960, last: 5023 }, 26); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 5024, last: 5119 }, 10); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 5120, last: 5759 }, 8); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 5952, last: 5969 }, 6); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 5970, last: 5971 }, 6); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 5972, last: 5983 }, 6); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 6016, last: 6070 }, 47); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 6071, last: 6077 }, 47); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 6078, last: 6085 }, 47); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 6086, last: 6086 }, 47); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 6087, last: 6088 }, 47); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 6089, last: 6099 }, 47); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 6100, last: 6108 }, 47); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 6109, last: 6109 }, 47); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 6110, last: 6143 }, 47); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 6144, last: 6276 }, 67); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 6277, last: 6278 }, 67); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 6279, last: 6312 }, 67); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 6313, last: 6313 }, 67); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 6314, last: 6319 }, 67); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 6320, last: 6399 }, 8); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 6400, last: 6431 }, 86); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 6432, last: 6434 }, 86); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 6435, last: 6438 }, 86); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 6439, last: 6452 }, 86); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 6453, last: 6454 }, 86); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 6455, last: 6459 }, 86); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 6460, last: 6479 }, 86); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 6624, last: 6655 }, 48); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 6832, last: 6846 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 7040, last: 7042 }, 79); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 7043, last: 7072 }, 79); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 7073, last: 7085 }, 79); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 7086, last: 7103 }, 79); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 7248, last: 7295 }, 71); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 7296, last: 7311 }, 23); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 7312, last: 7359 }, 27); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 7360, last: 7375 }, 79); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 7424, last: 7467 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 7468, last: 7521 }, 63); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 7522, last: 7530 }, 62); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 7531, last: 7543 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 7544, last: 7544 }, 63); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 7545, last: 7578 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 7579, last: 7615 }, 63); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 7616, last: 7679 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 7680, last: 7935 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 7936, last: 8124 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 8125, last: 8129 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 8130, last: 8140 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 8141, last: 8143 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 8144, last: 8156 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 8157, last: 8159 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 8160, last: 8172 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 8173, last: 8175 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 8176, last: 8188 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 8189, last: 8190 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 8191, last: 8191 }, 41); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 8192, last: 8214 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 8215, last: 8215 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 8216, last: 8253 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 8254, last: 8254 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 8255, last: 8303 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 8304, last: 8319 }, 63); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 8320, last: 8348 }, 62); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 8352, last: 8376 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 8377, last: 8377 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 8378, last: 8399 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 8528, last: 8591 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 11264, last: 11359 }, 29); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 11360, last: 11387 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 11388, last: 11388 }, 62); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 11389, last: 11389 }, 63); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 11390, last: 11391 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 11392, last: 11502 }, 11); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 11503, last: 11505 }, 11); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 11506, last: 11519 }, 11); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 11520, last: 11565 }, 28); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 11568, last: 11647 }, 83); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 11648, last: 11743 }, 26); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 11744, last: 11775 }, 23); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 11776, last: 11903 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 11904, last: 12255 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 12272, last: 12329 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 12330, last: 12335 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 12336, last: 12687 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 12688, last: 12703 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 12704, last: 12799 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 13056, last: 40959 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 42192, last: 42239 }, 64); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 42240, last: 42559 }, 85); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 42560, last: 42606 }, 23); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 42607, last: 42623 }, 23); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 42624, last: 42653 }, 23); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 42654, last: 42655 }, 23); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 42656, last: 42735 }, 4); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 42736, last: 42737 }, 4); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 42738, last: 42751 }, 4); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 42784, last: 42863 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 42864, last: 42864 }, 63); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 42865, last: 42887 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 42888, last: 42888 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 42889, last: 42999 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43000, last: 43001 }, 63); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43002, last: 43002 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43003, last: 43007 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43008, last: 43009 }, 88); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43010, last: 43010 }, 88); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43011, last: 43013 }, 88); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43014, last: 43014 }, 88); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43015, last: 43018 }, 88); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43019, last: 43019 }, 88); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43020, last: 43044 }, 88); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43045, last: 43046 }, 88); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43047, last: 43055 }, 88); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43136, last: 43137 }, 76); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43138, last: 43187 }, 76); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43188, last: 43205 }, 76); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43206, last: 43231 }, 76); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43232, last: 43249 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43250, last: 43262 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43263, last: 43263 }, 24); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43264, last: 43301 }, 46); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43302, last: 43309 }, 46); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43310, last: 43311 }, 46); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43360, last: 43391 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43488, last: 43492 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43493, last: 43493 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43494, last: 43519 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43616, last: 43643 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43644, last: 43644 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43645, last: 43647 }, 68); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43648, last: 43695 }, 81); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43696, last: 43696 }, 81); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43697, last: 43697 }, 81); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43698, last: 43700 }, 81); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43701, last: 43702 }, 81); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43703, last: 43704 }, 81); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43705, last: 43709 }, 81); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43710, last: 43711 }, 81); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43712, last: 43712 }, 81); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 43713, last: 43713 }, 81); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43714, last: 43743 }, 81); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43776, last: 43823 }, 26); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43824, last: 43867 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43868, last: 43871 }, 63); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43872, last: 43887 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 43888, last: 43967 }, 10); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 44032, last: 55295 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 63744, last: 64255 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 64256, last: 64262 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 64275, last: 64279 }, 2); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 64285, last: 64285 }, 44); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 64286, last: 64286 }, 44); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 64287, last: 64335 }, 44); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 64336, last: 64433 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 64434, last: 64449 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 64450, last: 65023 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 65040, last: 65055 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 65072, last: 65103 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 65136, last: 65136 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 65137, last: 65137 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 65138, last: 65138 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 65139, last: 65139 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 65140, last: 65140 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 65141, last: 65141 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 65142, last: 65142 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 65143, last: 65143 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 65144, last: 65144 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 65145, last: 65145 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 65146, last: 65146 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 65147, last: 65147 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 65148, last: 65148 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 65149, last: 65149 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 65150, last: 65150 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 65151, last: 65279 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 65280, last: 65519 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 66208, last: 66271 }, 9); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 66352, last: 66383 }, 30); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 66560, last: 66639 }, 25); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 66640, last: 66687 }, 77); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 66688, last: 66735 }, 74); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 66736, last: 66815 }, 73); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 67584, last: 67647 }, 12); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 68352, last: 68408 }, 3); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 68409, last: 68415 }, 3); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 68608, last: 68687 }, 72); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 68864, last: 68927 }, 75); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 69888, last: 69890 }, 7); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 69891, last: 69926 }, 7); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 69927, last: 69940 }, 7); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 69941, last: 69957 }, 7); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 69958, last: 69958 }, 7); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 69959, last: 69967 }, 7); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 71264, last: 71295 }, 67); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 93760, last: 93855 }, 66); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 110592, last: 110895 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 119552, last: 119647 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 119808, last: 120831 }, 61); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 122880, last: 122927 }, 29); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 123136, last: 123215 }, 45); explicit_value }),
    ({ let Ok(explicit_value) = non_base_range(crate::arguments::CodepointRange { first: 125184, last: 125258 }, 0); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 125259, last: 125279 }, 0); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 126464, last: 126719 }, 1); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 131072, last: 173791 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 173824, last: 191471 }, 90); explicit_value }),
    ({ let Ok(explicit_value) = base_range(crate::arguments::CodepointRange { first: 194560, last: 195103 }, 90); explicit_value }),
];


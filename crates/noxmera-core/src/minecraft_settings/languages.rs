//! Language names and availability from Mojang pack.mcmeta, stable releases 1.6.1–26.3.
// Source and refresh procedure: docs/sync/NATIVE_SYNC.md. No game assets are embedded.
use super::video::release;
#[derive(Clone, Copy)]
pub struct Language {
    pub code: &'static str,
    pub label: &'static str,
    ranges: &'static [(u32, u32)],
}
pub const LANGUAGES: &[Language] = &[
    Language {
        code: "af_za",
        label: "Afrikaans (Suid-Afrika) — af_za",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "ar_sa",
        label: "العربية (العالم العربي) — ar_sa",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "ast_es",
        label: "Asturianu (Asturies) — ast_es",
        ranges: &[(10704, 4294967295)],
    },
    Language {
        code: "az_az",
        label: "Azərbaycanca (Azərbaycan) — az_az",
        ranges: &[(10710, 4294967295)],
    },
    Language {
        code: "ba_ru",
        label: "Башҡортса (Башҡортостан, Рәсәй) — ba_ru",
        ranges: &[(11400, 4294967295)],
    },
    Language {
        code: "bar",
        label: "Boarisch (Bayern) — bar",
        ranges: &[(11301, 4294967295)],
    },
    Language {
        code: "be_by",
        label: "Беларуская (Беларусь) — be_by",
        ranges: &[(10900, 4294967295)],
    },
    Language {
        code: "be_latn",
        label: "Biełaruskaja (Biełaruś) — be_latn",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "bg_bg",
        label: "Български (България) — bg_bg",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "br_fr",
        label: "Brezhoneg (Breizh) — br_fr",
        ranges: &[(10900, 4294967295)],
    },
    Language {
        code: "brb",
        label: "Braobans (Braobant) — brb",
        ranges: &[(11300, 4294967295)],
    },
    Language {
        code: "bs_ba",
        label: "Bosanski (Bosna i Hercegovina) — bs_ba",
        ranges: &[(11200, 4294967295)],
    },
    Language {
        code: "ca_es",
        label: "Català (Catalunya) — ca_es",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "cs_cz",
        label: "Čeština (Česko) — cs_cz",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "cv_cu",
        label: "Чӑвашла (Чӑваш Ен, Раҫҫей) — cv_cu",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "cy_gb",
        label: "Cymraeg (Cymru) — cy_gb",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "da_dk",
        label: "Dansk (Danmark) — da_dk",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "de_alg",
        label: "Oschtallgaierisch (Allgai) — de_alg",
        ranges: &[(11200, 11299)],
    },
    Language {
        code: "de_at",
        label: "Deitsch (Österreich) — de_at",
        ranges: &[(11000, 4294967295)],
    },
    Language {
        code: "de_ch",
        label: "Schwiizerdütsch (Schwiiz) — de_ch",
        ranges: &[(11200, 4294967295)],
    },
    Language {
        code: "de_de",
        label: "Deutsch (Deutschland) — de_de",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "el_gr",
        label: "Ελληνικά (Ελλάδα) — el_gr",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "en_au",
        label: "English (Australia) — en_au",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "en_ca",
        label: "English (Canada) — en_ca",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "en_gb",
        label: "English (United Kingdom) — en_gb",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "en_nz",
        label: "English (New Zealand) — en_nz",
        ranges: &[(10900, 4294967295)],
    },
    Language {
        code: "en_pt",
        label: "Pirate Speak (The Seven Seas) — en_pt",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "en_ud",
        label: "ɥsᴉꞁᵷuƎ (uʍoᗡ ǝpᴉsd∩) — en_ud",
        ranges: &[(10900, 4294967295)],
    },
    Language {
        code: "en_us",
        label: "English (US) — en_us",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "en_ws",
        label: "Shakespearean English (Kingdom of England) — en_ws",
        ranges: &[(11200, 11299)],
    },
    Language {
        code: "enp",
        label: "Anglish (Oned Riches) — enp",
        ranges: &[(11300, 4294967295)],
    },
    Language {
        code: "enws",
        label: "Shakespearean English (Kingdom of England) — enws",
        ranges: &[(11300, 4294967295)],
    },
    Language {
        code: "eo_uy",
        label: "Esperanto (Esperantujo) — eo_uy",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "es_ar",
        label: "Español (Argentina) — es_ar",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "es_cl",
        label: "Español (Chile) — es_cl",
        ranges: &[(11200, 4294967295)],
    },
    Language {
        code: "es_ec",
        label: "Español (Ecuador) — es_ec",
        ranges: &[(11400, 4294967295)],
    },
    Language {
        code: "es_es",
        label: "Español (España) — es_es",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "es_mx",
        label: "Español (México) — es_mx",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "es_uy",
        label: "Español (Uruguay) — es_uy",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "es_ve",
        label: "Español (Venezuela) — es_ve",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "esan",
        label: "Andalûh (Andaluçía) — esan",
        ranges: &[(11400, 4294967295)],
    },
    Language {
        code: "et_ee",
        label: "Eesti keel (Eesti) — et_ee",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "eu_es",
        label: "Euskara (Euskal Herria) — eu_es",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "fa_ir",
        label: "فارسی (ايران) — fa_ir",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "fi_fi",
        label: "Suomi (Suomi) — fi_fi",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "fil_ph",
        label: "Filipino (Pilipinas) — fil_ph",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "fo_fo",
        label: "Føroyskt (Føroyar) — fo_fo",
        ranges: &[(10900, 4294967295)],
    },
    Language {
        code: "fr_ca",
        label: "Français (Canada) — fr_ca",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "fr_ch",
        label: "Français (Suisse) — fr_ch",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "fr_fr",
        label: "Français (France) — fr_fr",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "fra_de",
        label: "Fränggisch (Franggn) — fra_de",
        ranges: &[(11301, 4294967295)],
    },
    Language {
        code: "fur_it",
        label: "Furlan (Friûl) — fur_it",
        ranges: &[(11600, 4294967295)],
    },
    Language {
        code: "fy_nl",
        label: "Frysk (Fryslân) — fy_nl",
        ranges: &[(10900, 4294967295)],
    },
    Language {
        code: "ga_ie",
        label: "Gaeilge (Éire) — ga_ie",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "gd_gb",
        label: "Gàidhlig (Alba) — gd_gb",
        ranges: &[(10900, 4294967295)],
    },
    Language {
        code: "gl_es",
        label: "Galego (Galicia / Galiza) — gl_es",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "go_fr",
        label: "Galo (Bertègn) — go_fr",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "got_de",
        label: "𐌲𐌿𐍄𐍂𐌰𐌶𐌳𐌰 (𐌲𐌿𐍄𐌸𐌹𐌿𐌳𐌰) — got_de",
        ranges: &[(11400, 11499), (11903, 4294967295)],
    },
    Language {
        code: "gv_im",
        label: "Gaelg (Ellan Vannin) — gv_im",
        ranges: &[(10704, 11699)],
    },
    Language {
        code: "hal_ua",
        label: "Галицка (Галичина, Вкраїна) — hal_ua",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "haw_us",
        label: "ʻŌlelo Hawaiʻi (Hawaiʻi) — haw_us",
        ranges: &[(11000, 4294967295)],
    },
    Language {
        code: "he_il",
        label: "עברית (ישראל) — he_il",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "hi_in",
        label: "हिंदी (भारत) — hi_in",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "hn_no",
        label: "Høgnorsk (Norig) — hn_no",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "hr_hr",
        label: "Hrvatski (Hrvatska) — hr_hr",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "hu_hu",
        label: "Magyar (Magyarország) — hu_hu",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "hy_am",
        label: "Հայերեն (Հայաստան) — hy_am",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "id_id",
        label: "Bahasa Indonesia (Indonesia) — id_id",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "ig_ng",
        label: "Igbo (Naigeria) — ig_ng",
        ranges: &[(11200, 4294967295)],
    },
    Language {
        code: "io_en",
        label: "Ido (Idia) — io_en",
        ranges: &[(11200, 4294967295)],
    },
    Language {
        code: "io_ido",
        label: "Ido (Idia) — io_ido",
        ranges: &[(11100, 11199)],
    },
    Language {
        code: "is_is",
        label: "Íslenska (Ísland) — is_is",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "isv",
        label: "Medžuslovjansky (Slovjanščina) — isv",
        ranges: &[(11400, 4294967295)],
    },
    Language {
        code: "it_it",
        label: "Italiano (Italia) — it_it",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "ja_jp",
        label: "日本語 (日本) — ja_jp",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "jbo_en",
        label: "la .lojban. (la jbogu'e) — jbo_en",
        ranges: &[(10900, 4294967295)],
    },
    Language {
        code: "ka_ge",
        label: "ქართული (საქართველო) — ka_ge",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "kab_kab",
        label: "Taqbaylit (Dzayer) — kab_kab",
        ranges: &[(11200, 11499)],
    },
    Language {
        code: "kk_kz",
        label: "Қазақша (Қазақстан) — kk_kz",
        ranges: &[(11301, 4294967295)],
    },
    Language {
        code: "kn_in",
        label: "ಕನ್ನಡ (ಭಾರತ) — kn_in",
        ranges: &[(11200, 4294967295)],
    },
    Language {
        code: "ko_kr",
        label: "한국어 (대한민국) — ko_kr",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "ksh",
        label: "Kölsch/Ripoarisch (Rhingland) — ksh",
        ranges: &[(11300, 4294967295)],
    },
    Language {
        code: "ksh_de",
        label: "Kölsch/Ripoarisch (Rhingland) — ksh_de",
        ranges: &[(10900, 11299)],
    },
    Language {
        code: "kw_gb",
        label: "Kernewek (Kernow) — kw_gb",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "ky_kg",
        label: "Кыргызча (Кыргызстан) — ky_kg",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "la_la",
        label: "Latina (Latium) — la_la",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "lb_lu",
        label: "Lëtzebuergesch (Lëtzebuerg) — lb_lu",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "li_li",
        label: "Limburgs (Limburg) — li_li",
        ranges: &[(10900, 4294967295)],
    },
    Language {
        code: "lmo",
        label: "Lombard (Lombardia) — lmo",
        ranges: &[(11500, 4294967295)],
    },
    Language {
        code: "lo_la",
        label: "ລາວ (ປະເທດລາວ) — lo_la",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "lol_us",
        label: "LOLCAT (Kingdom of Cats) — lol_us",
        ranges: &[(10900, 4294967295)],
    },
    Language {
        code: "lt_lt",
        label: "Lietuvių (Lietuva) — lt_lt",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "lv_lv",
        label: "Latviešu (Latvija) — lv_lv",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "lzh",
        label: "文言 (華夏) — lzh",
        ranges: &[(11500, 4294967295)],
    },
    Language {
        code: "mi_nz",
        label: "Te Reo Māori (Aotearoa) — mi_nz",
        ranges: &[(10704, 11699)],
    },
    Language {
        code: "mk_mk",
        label: "Македонски (Северна Македонија) — mk_mk",
        ranges: &[(10900, 4294967295)],
    },
    Language {
        code: "mn_mn",
        label: "Монгол (Монгол Улс) — mn_mn",
        ranges: &[(11000, 4294967295)],
    },
    Language {
        code: "moh_ca",
        label: "Kanien’kéha, (Kanien'kehá:ka) — moh_ca",
        ranges: &[(11301, 11499)],
    },
    Language {
        code: "ms_my",
        label: "Bahasa Melayu (Malaysia) — ms_my",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "mt_mt",
        label: "Malti (Malta) — mt_mt",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "nah",
        label: "Mēxikatlahtōlli (Mēxiko) — nah",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "nds_de",
        label: "Plattdüütsch (Düütschland) — nds_de",
        ranges: &[(10704, 4294967295)],
    },
    Language {
        code: "nl_be",
        label: "Vlaams (België) — nl_be",
        ranges: &[(11200, 4294967295)],
    },
    Language {
        code: "nl_nl",
        label: "Nederlands (Nederland) — nl_nl",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "nn_no",
        label: "Norsk nynorsk (Noreg) — nn_no",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "no_no",
        label: "Norsk bokmål (Norge) — no_no",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "nuk",
        label: "Nuučaan̓uł (Nuučaan̓ułʔatḥ) — nuk",
        ranges: &[(11301, 11499)],
    },
    Language {
        code: "oc_fr",
        label: "Occitan (Occitània) — oc_fr",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "oj_ca",
        label: "Ojibwemowin (Anishinaabewaki) — oj_ca",
        ranges: &[(11200, 11499)],
    },
    Language {
        code: "ovd",
        label: "Övdalska (Swerre) — ovd",
        ranges: &[(11300, 4294967295)],
    },
    Language {
        code: "pl_pl",
        label: "Polski (Polska) — pl_pl",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "pls",
        label: "Ngiiwà (Ndanìꞌngà) — pls",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "pt_br",
        label: "Português (Brasil) — pt_br",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "pt_pt",
        label: "Português (Portugal) — pt_pt",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "qcb_es",
        label: "Cántabru/Montañés (Cantabria) — qcb_es",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "qid",
        label: "Bhs. Indonesia edjaän lama (Indonesia tempo doeloe) — qid",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "qya_aa",
        label: "Quenya (Arda) — qya_aa",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "ro_ro",
        label: "Română (România) — ro_ro",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "rpr",
        label: "Русскій дореформенный (Россійская имперія) — rpr",
        ranges: &[(11500, 4294967295)],
    },
    Language {
        code: "ru_ru",
        label: "Русский (Россия) — ru_ru",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "ry_ua",
        label: "Руснацькый (Пудкарпатя, Украина) — ry_ua",
        ranges: &[(11800, 4294967295)],
    },
    Language {
        code: "sah_sah",
        label: "Сахалыы (Cаха Сирэ) — sah_sah",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "scn",
        label: "Sicilianu (Sicilia) — scn",
        ranges: &[(11400, 11499)],
    },
    Language {
        code: "se_no",
        label: "Davvisámegiella (Sápmi) — se_no",
        ranges: &[(10800, 4294967295)],
    },
    Language {
        code: "sk_sk",
        label: "Slovenčina (Slovensko) — sk_sk",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "sl_si",
        label: "Slovenščina (Slovenija) — sl_si",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "so_so",
        label: "Soomaali (Soomaaliya) — so_so",
        ranges: &[(10900, 4294967295)],
    },
    Language {
        code: "sq_al",
        label: "Shqip (Shqipëri) — sq_al",
        ranges: &[(10900, 4294967295)],
    },
    Language {
        code: "sr_cs",
        label: "Srpski (Srbija) — sr_cs",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "sr_sp",
        label: "Српски (Србија) — sr_sp",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "sv_se",
        label: "Svenska (Sverige) — sv_se",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "swg",
        label: "Oschdallgaiarisch (Allgai) — swg",
        ranges: &[(11300, 11499), (11600, 11699)],
    },
    Language {
        code: "swg_de",
        label: "Oschdallgaierisch (Allgai) — swg_de",
        ranges: &[(11000, 11199)],
    },
    Language {
        code: "sxu",
        label: "Säggs’sch (Saggsn) — sxu",
        ranges: &[(11300, 4294967295)],
    },
    Language {
        code: "szl",
        label: "Ślōnski (Gōrny Ślōnsk) — szl",
        ranges: &[(11300, 4294967295)],
    },
    Language {
        code: "ta_in",
        label: "தமிழ் (இந்தியா) — ta_in",
        ranges: &[(11200, 4294967295)],
    },
    Language {
        code: "th_th",
        label: "ไทย (ประเทศไทย) — th_th",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "tl_ph",
        label: "Tagalog (Pilipinas) — tl_ph",
        ranges: &[(11400, 4294967295)],
    },
    Language {
        code: "tlh_aa",
        label: "tlhIngan Hol (tlhIngan wo') — tlh_aa",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "tok",
        label: "toki pona (kulupu pona) — tok",
        ranges: &[(11600, 4294967295)],
    },
    Language {
        code: "tr_tr",
        label: "Türkçe (Türkiye) — tr_tr",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "tt_ru",
        label: "Татарча (Татарстан, Рәсәй) — tt_ru",
        ranges: &[(11301, 4294967295)],
    },
    Language {
        code: "tzl_tzl",
        label: "Talossan (Talossa) — tzl_tzl",
        ranges: &[(10900, 11499)],
    },
    Language {
        code: "tzo_mx",
        label: "Bats'i k'op (Jobel) — tzo_mx",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "uk_ua",
        label: "Українська (Україна) — uk_ua",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "uz_uz",
        label: "O'zbekcha (O'zbekiston) — uz_uz",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "val_es",
        label: "Català (Valencià) (País Valencià) — val_es",
        ranges: &[(10704, 4294967295)],
    },
    Language {
        code: "vec_it",
        label: "Vèneto (Veneto) — vec_it",
        ranges: &[(11200, 4294967295)],
    },
    Language {
        code: "vi_vn",
        label: "Tiếng Việt (Việt Nam) — vi_vn",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "vp_vl",
        label: "Viossa (Vilant) — vp_vl",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "vro",
        label: "Võro (Eesti) — vro",
        ranges: &[(11903, 4294967295)],
    },
    Language {
        code: "yi_de",
        label: "ייִדיש (אשכנזיש יידן) — yi_de",
        ranges: &[(11400, 4294967295)],
    },
    Language {
        code: "yo_ng",
        label: "Yorùbá (Nàìjíríà) — yo_ng",
        ranges: &[(11200, 4294967295)],
    },
    Language {
        code: "zh_cn",
        label: "简体中文 (中国大陆) — zh_cn",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "zh_hk",
        label: "繁體中文 (香港特別行政區) — zh_hk",
        ranges: &[(11500, 4294967295)],
    },
    Language {
        code: "zh_tw",
        label: "繁體中文 (台灣) — zh_tw",
        ranges: &[(10601, 4294967295)],
    },
    Language {
        code: "zlm_arab",
        label: "بهاس ملايو (مليسيا) — zlm_arab",
        ranges: &[(11700, 4294967295)],
    },
];
pub fn supported(code: &str, minecraft: &str) -> bool {
    let Some(v) = release(minecraft) else {
        return code == "en_us";
    };
    LANGUAGES.iter().find(|l| l.code == code).is_some_and(|l| {
        l.ranges
            .iter()
            .any(|&(start, end)| (start..=end).contains(&v))
    })
}
pub fn valid(code: &str) -> bool {
    LANGUAGES.iter().any(|l| l.code == code)
}
pub fn serialized(code: &str, minecraft: &str) -> Option<String> {
    if !supported(code, minecraft) {
        return None;
    }
    if release(minecraft).is_some_and(|v| v < 11100) {
        let (language, region) = code.split_once('_')?;
        Some(format!("{language}_{}", region.to_ascii_uppercase()))
    } else {
        Some(code.to_owned())
    }
}

//! `TYPO3\CMS\Core\Country`: countries as property values of models.

use typo3_php::{Array, Object, Value};

pub const COUNTRY: &str = "TYPO3\\CMS\\Core\\Country\\Country";

/// Alpha-2 and alpha-3 code, name, numeric code, flag and official name.
type Data = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
);

/// A `Country` object.
pub struct Country(&'static Data);

impl Country {
    /// `CountryProvider::getByAlpha2IsoCode()`.
    pub fn by_alpha2_iso_code(iso_code: &str) -> Option<Self> {
        COUNTRIES
            .iter()
            .find(|country| country.0.eq_ignore_ascii_case(iso_code))
            .map(Self)
    }

    /// `CountryProvider::getByIsoCode()`: by alpha-2 or alpha-3 code.
    pub fn by_iso_code(iso_code: &str) -> Option<Self> {
        Self::by_alpha2_iso_code(iso_code).or_else(|| {
            Self::all().find(|country| country.0.1.eq_ignore_ascii_case(iso_code))
        })
    }

    /// `CountryProvider::getAll()`.
    pub fn all() -> impl Iterator<Item = Self> {
        COUNTRIES.iter().map(Self)
    }

    /// `getName()`.
    pub fn name(&self) -> &'static str {
        self.0.2
    }

    /// `getAlpha2IsoCode()`.
    pub fn alpha2_iso_code(&self) -> &'static str {
        self.0.0
    }

    /// `getAlpha3IsoCode()`.
    pub fn alpha3_iso_code(&self) -> &'static str {
        self.0.1
    }

    /// `getOfficialName()`.
    pub fn official_name(&self) -> Option<&'static str> {
        self.0.5
    }

    /// `getLocalizedNameLabel()`.
    pub fn localized_name_label(&self) -> String {
        self.label("name")
    }

    /// `getLocalizedOfficialNameLabel()`.
    pub fn localized_official_name_label(&self) -> String {
        self.label("official_name")
    }

    fn label(&self, kind: &str) -> String {
        format!(
            "LLL:EXT:core/Resources/Private/Language/Iso/countries.xlf:{}.{kind}",
            self.0.0
        )
    }

    fn get(&self, method: &str) -> Option<Value> {
        let (alpha2, alpha3, name, numeric, flag, official_name) = *self.0;
        Some(match method.to_ascii_lowercase().as_str() {
            "getalpha2isocode" => alpha2.into(),
            "getalpha3isocode" => alpha3.into(),
            "getname" => name.into(),
            "getnumericrepresentation" => numeric.into(),
            "getflag" => flag.into(),
            "getofficialname" => official_name.into(),
            "getlocalizednamelabel" | "__tostring" => self.label("name").into(),
            "getlocalizedofficialnamelabel" => self.label("official_name").into(),
            _ => return None,
        })
    }
}

impl Object for Country {
    fn class_name(&self) -> &str {
        COUNTRY
    }

    fn properties(&self) -> Array {
        let (alpha2, alpha3, name, numeric, flag, official_name) = *self.0;
        [
            ("alpha2", Value::from(alpha2)),
            ("alpha3", alpha3.into()),
            ("name", name.into()),
            ("numeric", numeric.into()),
            ("flag", flag.into()),
            ("officialName", official_name.into()),
        ]
        .into_iter()
        .collect()
    }

    fn public_properties(&self) -> Array {
        Array::new()
    }

    fn has_method(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    fn call_method(&self, name: &str, _: Vec<Value>) -> Result<Value, typo3_php::Error> {
        self.get(name).ok_or_else(|| {
            typo3_php::Error::new(
                typo3_php::Error::ERROR,
                format!("Call to undefined method {COUNTRY}::{name}()"),
            )
        })
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        Some(self.label("name").into_bytes())
    }

    fn instance_of(&self, class: &str) -> bool {
        [COUNTRY, "Stringable"]
            .iter()
            .any(|name| name.eq_ignore_ascii_case(class))
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

/// `CountryProvider::$rawData`.
#[rustfmt::skip]
static COUNTRIES: [Data; 249] = [
    ("AD", "AND", "Andorra", "020", "🇦🇩", Some("Principality of Andorra")),
    ("AE", "ARE", "United Arab Emirates", "784", "🇦🇪", None),
    ("AF", "AFG", "Afghanistan", "004", "🇦🇫", Some("Islamic Republic of Afghanistan")),
    ("AG", "ATG", "Antigua and Barbuda", "028", "🇦🇬", None),
    ("AI", "AIA", "Anguilla", "660", "🇦🇮", None),
    ("AL", "ALB", "Albania", "008", "🇦🇱", Some("Republic of Albania")),
    ("AM", "ARM", "Armenia", "051", "🇦🇲", Some("Republic of Armenia")),
    ("AO", "AGO", "Angola", "024", "🇦🇴", Some("Republic of Angola")),
    ("AQ", "ATA", "Antarctica", "010", "🇦🇶", None),
    ("AR", "ARG", "Argentina", "032", "🇦🇷", Some("Argentine Republic")),
    ("AS", "ASM", "American Samoa", "016", "🇦🇸", None),
    ("AT", "AUT", "Austria", "040", "🇦🇹", Some("Republic of Austria")),
    ("AU", "AUS", "Australia", "036", "🇦🇺", None),
    ("AW", "ABW", "Aruba", "533", "🇦🇼", None),
    ("AX", "ALA", "Åland Islands", "248", "🇦🇽", None),
    ("AZ", "AZE", "Azerbaijan", "031", "🇦🇿", Some("Republic of Azerbaijan")),
    ("BA", "BIH", "Bosnia and Herzegovina", "070", "🇧🇦", Some("Republic of Bosnia and Herzegovina")),
    ("BB", "BRB", "Barbados", "052", "🇧🇧", None),
    ("BD", "BGD", "Bangladesh", "050", "🇧🇩", Some("People's Republic of Bangladesh")),
    ("BE", "BEL", "Belgium", "056", "🇧🇪", Some("Kingdom of Belgium")),
    ("BF", "BFA", "Burkina Faso", "854", "🇧🇫", None),
    ("BG", "BGR", "Bulgaria", "100", "🇧🇬", Some("Republic of Bulgaria")),
    ("BH", "BHR", "Bahrain", "048", "🇧🇭", Some("Kingdom of Bahrain")),
    ("BI", "BDI", "Burundi", "108", "🇧🇮", Some("Republic of Burundi")),
    ("BJ", "BEN", "Benin", "204", "🇧🇯", Some("Republic of Benin")),
    ("BL", "BLM", "Saint Barthélemy", "652", "🇧🇱", None),
    ("BM", "BMU", "Bermuda", "060", "🇧🇲", None),
    ("BN", "BRN", "Brunei Darussalam", "096", "🇧🇳", None),
    ("BO", "BOL", "Bolivia, Plurinational State of", "068", "🇧🇴", Some("Plurinational State of Bolivia")),
    ("BQ", "BES", "Bonaire, Sint Eustatius and Saba", "535", "🇧🇶", Some("Bonaire, Sint Eustatius and Saba")),
    ("BR", "BRA", "Brazil", "076", "🇧🇷", Some("Federative Republic of Brazil")),
    ("BS", "BHS", "Bahamas", "044", "🇧🇸", Some("Commonwealth of the Bahamas")),
    ("BT", "BTN", "Bhutan", "064", "🇧🇹", Some("Kingdom of Bhutan")),
    ("BV", "BVT", "Bouvet Island", "074", "🇧🇻", None),
    ("BW", "BWA", "Botswana", "072", "🇧🇼", Some("Republic of Botswana")),
    ("BY", "BLR", "Belarus", "112", "🇧🇾", Some("Republic of Belarus")),
    ("BZ", "BLZ", "Belize", "084", "🇧🇿", None),
    ("CA", "CAN", "Canada", "124", "🇨🇦", None),
    ("CC", "CCK", "Cocos (Keeling) Islands", "166", "🇨🇨", None),
    ("CD", "COD", "Congo, The Democratic Republic of the", "180", "🇨🇩", None),
    ("CF", "CAF", "Central African Republic", "140", "🇨🇫", None),
    ("CG", "COG", "Congo", "178", "🇨🇬", Some("Republic of the Congo")),
    ("CH", "CHE", "Switzerland", "756", "🇨🇭", Some("Swiss Confederation")),
    ("CI", "CIV", "Côte d'Ivoire", "384", "🇨🇮", Some("Republic of Côte d'Ivoire")),
    ("CK", "COK", "Cook Islands", "184", "🇨🇰", None),
    ("CL", "CHL", "Chile", "152", "🇨🇱", Some("Republic of Chile")),
    ("CM", "CMR", "Cameroon", "120", "🇨🇲", Some("Republic of Cameroon")),
    ("CN", "CHN", "China", "156", "🇨🇳", Some("People's Republic of China")),
    ("CO", "COL", "Colombia", "170", "🇨🇴", Some("Republic of Colombia")),
    ("CR", "CRI", "Costa Rica", "188", "🇨🇷", Some("Republic of Costa Rica")),
    ("CU", "CUB", "Cuba", "192", "🇨🇺", Some("Republic of Cuba")),
    ("CV", "CPV", "Cabo Verde", "132", "🇨🇻", Some("Republic of Cabo Verde")),
    ("CW", "CUW", "Curaçao", "531", "🇨🇼", Some("Curaçao")),
    ("CX", "CXR", "Christmas Island", "162", "🇨🇽", None),
    ("CY", "CYP", "Cyprus", "196", "🇨🇾", Some("Republic of Cyprus")),
    ("CZ", "CZE", "Czechia", "203", "🇨🇿", Some("Czech Republic")),
    ("DE", "DEU", "Germany", "276", "🇩🇪", Some("Federal Republic of Germany")),
    ("DJ", "DJI", "Djibouti", "262", "🇩🇯", Some("Republic of Djibouti")),
    ("DK", "DNK", "Denmark", "208", "🇩🇰", Some("Kingdom of Denmark")),
    ("DM", "DMA", "Dominica", "212", "🇩🇲", Some("Commonwealth of Dominica")),
    ("DO", "DOM", "Dominican Republic", "214", "🇩🇴", None),
    ("DZ", "DZA", "Algeria", "012", "🇩🇿", Some("People's Democratic Republic of Algeria")),
    ("EC", "ECU", "Ecuador", "218", "🇪🇨", Some("Republic of Ecuador")),
    ("EE", "EST", "Estonia", "233", "🇪🇪", Some("Republic of Estonia")),
    ("EG", "EGY", "Egypt", "818", "🇪🇬", Some("Arab Republic of Egypt")),
    ("EH", "ESH", "Western Sahara", "732", "🇪🇭", None),
    ("ER", "ERI", "Eritrea", "232", "🇪🇷", Some("the State of Eritrea")),
    ("ES", "ESP", "Spain", "724", "🇪🇸", Some("Kingdom of Spain")),
    ("ET", "ETH", "Ethiopia", "231", "🇪🇹", Some("Federal Democratic Republic of Ethiopia")),
    ("FI", "FIN", "Finland", "246", "🇫🇮", Some("Republic of Finland")),
    ("FJ", "FJI", "Fiji", "242", "🇫🇯", Some("Republic of Fiji")),
    ("FK", "FLK", "Falkland Islands (Malvinas)", "238", "🇫🇰", None),
    ("FM", "FSM", "Micronesia, Federated States of", "583", "🇫🇲", Some("Federated States of Micronesia")),
    ("FO", "FRO", "Faroe Islands", "234", "🇫🇴", None),
    ("FR", "FRA", "France", "250", "🇫🇷", Some("French Republic")),
    ("GA", "GAB", "Gabon", "266", "🇬🇦", Some("Gabonese Republic")),
    ("GB", "GBR", "United Kingdom", "826", "🇬🇧", Some("United Kingdom of Great Britain and Northern Ireland")),
    ("GD", "GRD", "Grenada", "308", "🇬🇩", None),
    ("GE", "GEO", "Georgia", "268", "🇬🇪", None),
    ("GF", "GUF", "French Guiana", "254", "🇬🇫", None),
    ("GG", "GGY", "Guernsey", "831", "🇬🇬", None),
    ("GH", "GHA", "Ghana", "288", "🇬🇭", Some("Republic of Ghana")),
    ("GI", "GIB", "Gibraltar", "292", "🇬🇮", None),
    ("GL", "GRL", "Greenland", "304", "🇬🇱", None),
    ("GM", "GMB", "Gambia", "270", "🇬🇲", Some("Republic of the Gambia")),
    ("GN", "GIN", "Guinea", "324", "🇬🇳", Some("Republic of Guinea")),
    ("GP", "GLP", "Guadeloupe", "312", "🇬🇵", None),
    ("GQ", "GNQ", "Equatorial Guinea", "226", "🇬🇶", Some("Republic of Equatorial Guinea")),
    ("GR", "GRC", "Greece", "300", "🇬🇷", Some("Hellenic Republic")),
    ("GS", "SGS", "South Georgia and the South Sandwich Islands", "239", "🇬🇸", None),
    ("GT", "GTM", "Guatemala", "320", "🇬🇹", Some("Republic of Guatemala")),
    ("GU", "GUM", "Guam", "316", "🇬🇺", None),
    ("GW", "GNB", "Guinea-Bissau", "624", "🇬🇼", Some("Republic of Guinea-Bissau")),
    ("GY", "GUY", "Guyana", "328", "🇬🇾", Some("Republic of Guyana")),
    ("HK", "HKG", "Hong Kong", "344", "🇭🇰", Some("Hong Kong Special Administrative Region of China")),
    ("HM", "HMD", "Heard Island and McDonald Islands", "334", "🇭🇲", None),
    ("HN", "HND", "Honduras", "340", "🇭🇳", Some("Republic of Honduras")),
    ("HR", "HRV", "Croatia", "191", "🇭🇷", Some("Republic of Croatia")),
    ("HT", "HTI", "Haiti", "332", "🇭🇹", Some("Republic of Haiti")),
    ("HU", "HUN", "Hungary", "348", "🇭🇺", Some("Hungary")),
    ("ID", "IDN", "Indonesia", "360", "🇮🇩", Some("Republic of Indonesia")),
    ("IE", "IRL", "Ireland", "372", "🇮🇪", None),
    ("IL", "ISR", "Israel", "376", "🇮🇱", Some("State of Israel")),
    ("IM", "IMN", "Isle of Man", "833", "🇮🇲", None),
    ("IN", "IND", "India", "356", "🇮🇳", Some("Republic of India")),
    ("IO", "IOT", "British Indian Ocean Territory", "086", "🇮🇴", None),
    ("IQ", "IRQ", "Iraq", "368", "🇮🇶", Some("Republic of Iraq")),
    ("IR", "IRN", "Iran, Islamic Republic of", "364", "🇮🇷", Some("Islamic Republic of Iran")),
    ("IS", "ISL", "Iceland", "352", "🇮🇸", Some("Republic of Iceland")),
    ("IT", "ITA", "Italy", "380", "🇮🇹", Some("Italian Republic")),
    ("JE", "JEY", "Jersey", "832", "🇯🇪", None),
    ("JM", "JAM", "Jamaica", "388", "🇯🇲", None),
    ("JO", "JOR", "Jordan", "400", "🇯🇴", Some("Hashemite Kingdom of Jordan")),
    ("JP", "JPN", "Japan", "392", "🇯🇵", None),
    ("KE", "KEN", "Kenya", "404", "🇰🇪", Some("Republic of Kenya")),
    ("KG", "KGZ", "Kyrgyzstan", "417", "🇰🇬", Some("Kyrgyz Republic")),
    ("KH", "KHM", "Cambodia", "116", "🇰🇭", Some("Kingdom of Cambodia")),
    ("KI", "KIR", "Kiribati", "296", "🇰🇮", Some("Republic of Kiribati")),
    ("KM", "COM", "Comoros", "174", "🇰🇲", Some("Union of the Comoros")),
    ("KN", "KNA", "Saint Kitts and Nevis", "659", "🇰🇳", None),
    ("KP", "PRK", "Korea, Democratic People's Republic of", "408", "🇰🇵", Some("Democratic People's Republic of Korea")),
    ("KR", "KOR", "Korea, Republic of", "410", "🇰🇷", None),
    ("KW", "KWT", "Kuwait", "414", "🇰🇼", Some("State of Kuwait")),
    ("KY", "CYM", "Cayman Islands", "136", "🇰🇾", None),
    ("KZ", "KAZ", "Kazakhstan", "398", "🇰🇿", Some("Republic of Kazakhstan")),
    ("LA", "LAO", "Lao People's Democratic Republic", "418", "🇱🇦", None),
    ("LB", "LBN", "Lebanon", "422", "🇱🇧", Some("Lebanese Republic")),
    ("LC", "LCA", "Saint Lucia", "662", "🇱🇨", None),
    ("LI", "LIE", "Liechtenstein", "438", "🇱🇮", Some("Principality of Liechtenstein")),
    ("LK", "LKA", "Sri Lanka", "144", "🇱🇰", Some("Democratic Socialist Republic of Sri Lanka")),
    ("LR", "LBR", "Liberia", "430", "🇱🇷", Some("Republic of Liberia")),
    ("LS", "LSO", "Lesotho", "426", "🇱🇸", Some("Kingdom of Lesotho")),
    ("LT", "LTU", "Lithuania", "440", "🇱🇹", Some("Republic of Lithuania")),
    ("LU", "LUX", "Luxembourg", "442", "🇱🇺", Some("Grand Duchy of Luxembourg")),
    ("LV", "LVA", "Latvia", "428", "🇱🇻", Some("Republic of Latvia")),
    ("LY", "LBY", "Libya", "434", "🇱🇾", Some("Libya")),
    ("MA", "MAR", "Morocco", "504", "🇲🇦", Some("Kingdom of Morocco")),
    ("MC", "MCO", "Monaco", "492", "🇲🇨", Some("Principality of Monaco")),
    ("MD", "MDA", "Moldova, Republic of", "498", "🇲🇩", Some("Republic of Moldova")),
    ("ME", "MNE", "Montenegro", "499", "🇲🇪", Some("Montenegro")),
    ("MF", "MAF", "Saint Martin (French part)", "663", "🇲🇫", None),
    ("MG", "MDG", "Madagascar", "450", "🇲🇬", Some("Republic of Madagascar")),
    ("MH", "MHL", "Marshall Islands", "584", "🇲🇭", Some("Republic of the Marshall Islands")),
    ("MK", "MKD", "North Macedonia", "807", "🇲🇰", Some("Republic of North Macedonia")),
    ("ML", "MLI", "Mali", "466", "🇲🇱", Some("Republic of Mali")),
    ("MM", "MMR", "Myanmar", "104", "🇲🇲", Some("Republic of Myanmar")),
    ("MN", "MNG", "Mongolia", "496", "🇲🇳", None),
    ("MO", "MAC", "Macao", "446", "🇲🇴", Some("Macao Special Administrative Region of China")),
    ("MP", "MNP", "Northern Mariana Islands", "580", "🇲🇵", Some("Commonwealth of the Northern Mariana Islands")),
    ("MQ", "MTQ", "Martinique", "474", "🇲🇶", None),
    ("MR", "MRT", "Mauritania", "478", "🇲🇷", Some("Islamic Republic of Mauritania")),
    ("MS", "MSR", "Montserrat", "500", "🇲🇸", None),
    ("MT", "MLT", "Malta", "470", "🇲🇹", Some("Republic of Malta")),
    ("MU", "MUS", "Mauritius", "480", "🇲🇺", Some("Republic of Mauritius")),
    ("MV", "MDV", "Maldives", "462", "🇲🇻", Some("Republic of Maldives")),
    ("MW", "MWI", "Malawi", "454", "🇲🇼", Some("Republic of Malawi")),
    ("MX", "MEX", "Mexico", "484", "🇲🇽", Some("United Mexican States")),
    ("MY", "MYS", "Malaysia", "458", "🇲🇾", None),
    ("MZ", "MOZ", "Mozambique", "508", "🇲🇿", Some("Republic of Mozambique")),
    ("NA", "NAM", "Namibia", "516", "🇳🇦", Some("Republic of Namibia")),
    ("NC", "NCL", "New Caledonia", "540", "🇳🇨", None),
    ("NE", "NER", "Niger", "562", "🇳🇪", Some("Republic of the Niger")),
    ("NF", "NFK", "Norfolk Island", "574", "🇳🇫", None),
    ("NG", "NGA", "Nigeria", "566", "🇳🇬", Some("Federal Republic of Nigeria")),
    ("NI", "NIC", "Nicaragua", "558", "🇳🇮", Some("Republic of Nicaragua")),
    ("NL", "NLD", "Netherlands", "528", "🇳🇱", Some("Kingdom of the Netherlands")),
    ("NO", "NOR", "Norway", "578", "🇳🇴", Some("Kingdom of Norway")),
    ("NP", "NPL", "Nepal", "524", "🇳🇵", Some("Federal Democratic Republic of Nepal")),
    ("NR", "NRU", "Nauru", "520", "🇳🇷", Some("Republic of Nauru")),
    ("NU", "NIU", "Niue", "570", "🇳🇺", Some("Niue")),
    ("NZ", "NZL", "New Zealand", "554", "🇳🇿", None),
    ("OM", "OMN", "Oman", "512", "🇴🇲", Some("Sultanate of Oman")),
    ("PA", "PAN", "Panama", "591", "🇵🇦", Some("Republic of Panama")),
    ("PE", "PER", "Peru", "604", "🇵🇪", Some("Republic of Peru")),
    ("PF", "PYF", "French Polynesia", "258", "🇵🇫", None),
    ("PG", "PNG", "Papua New Guinea", "598", "🇵🇬", Some("Independent State of Papua New Guinea")),
    ("PH", "PHL", "Philippines", "608", "🇵🇭", Some("Republic of the Philippines")),
    ("PK", "PAK", "Pakistan", "586", "🇵🇰", Some("Islamic Republic of Pakistan")),
    ("PL", "POL", "Poland", "616", "🇵🇱", Some("Republic of Poland")),
    ("PM", "SPM", "Saint Pierre and Miquelon", "666", "🇵🇲", None),
    ("PN", "PCN", "Pitcairn", "612", "🇵🇳", None),
    ("PR", "PRI", "Puerto Rico", "630", "🇵🇷", None),
    ("PS", "PSE", "Palestine, State of", "275", "🇵🇸", Some("the State of Palestine")),
    ("PT", "PRT", "Portugal", "620", "🇵🇹", Some("Portuguese Republic")),
    ("PW", "PLW", "Palau", "585", "🇵🇼", Some("Republic of Palau")),
    ("PY", "PRY", "Paraguay", "600", "🇵🇾", Some("Republic of Paraguay")),
    ("QA", "QAT", "Qatar", "634", "🇶🇦", Some("State of Qatar")),
    ("RE", "REU", "Réunion", "638", "🇷🇪", None),
    ("RO", "ROU", "Romania", "642", "🇷🇴", None),
    ("RS", "SRB", "Serbia", "688", "🇷🇸", Some("Republic of Serbia")),
    ("RU", "RUS", "Russian Federation", "643", "🇷🇺", None),
    ("RW", "RWA", "Rwanda", "646", "🇷🇼", Some("Rwandese Republic")),
    ("SA", "SAU", "Saudi Arabia", "682", "🇸🇦", Some("Kingdom of Saudi Arabia")),
    ("SB", "SLB", "Solomon Islands", "090", "🇸🇧", None),
    ("SC", "SYC", "Seychelles", "690", "🇸🇨", Some("Republic of Seychelles")),
    ("SD", "SDN", "Sudan", "729", "🇸🇩", Some("Republic of the Sudan")),
    ("SE", "SWE", "Sweden", "752", "🇸🇪", Some("Kingdom of Sweden")),
    ("SG", "SGP", "Singapore", "702", "🇸🇬", Some("Republic of Singapore")),
    ("SH", "SHN", "Saint Helena, Ascension and Tristan da Cunha", "654", "🇸🇭", None),
    ("SI", "SVN", "Slovenia", "705", "🇸🇮", Some("Republic of Slovenia")),
    ("SJ", "SJM", "Svalbard and Jan Mayen", "744", "🇸🇯", None),
    ("SK", "SVK", "Slovakia", "703", "🇸🇰", Some("Slovak Republic")),
    ("SL", "SLE", "Sierra Leone", "694", "🇸🇱", Some("Republic of Sierra Leone")),
    ("SM", "SMR", "San Marino", "674", "🇸🇲", Some("Republic of San Marino")),
    ("SN", "SEN", "Senegal", "686", "🇸🇳", Some("Republic of Senegal")),
    ("SO", "SOM", "Somalia", "706", "🇸🇴", Some("Federal Republic of Somalia")),
    ("SR", "SUR", "Suriname", "740", "🇸🇷", Some("Republic of Suriname")),
    ("SS", "SSD", "South Sudan", "728", "🇸🇸", Some("Republic of South Sudan")),
    ("ST", "STP", "Sao Tome and Principe", "678", "🇸🇹", Some("Democratic Republic of Sao Tome and Principe")),
    ("SV", "SLV", "El Salvador", "222", "🇸🇻", Some("Republic of El Salvador")),
    ("SX", "SXM", "Sint Maarten (Dutch part)", "534", "🇸🇽", Some("Sint Maarten (Dutch part)")),
    ("SY", "SYR", "Syrian Arab Republic", "760", "🇸🇾", None),
    ("SZ", "SWZ", "Eswatini", "748", "🇸🇿", Some("Kingdom of Eswatini")),
    ("TC", "TCA", "Turks and Caicos Islands", "796", "🇹🇨", None),
    ("TD", "TCD", "Chad", "148", "🇹🇩", Some("Republic of Chad")),
    ("TF", "ATF", "French Southern Territories", "260", "🇹🇫", None),
    ("TG", "TGO", "Togo", "768", "🇹🇬", Some("Togolese Republic")),
    ("TH", "THA", "Thailand", "764", "🇹🇭", Some("Kingdom of Thailand")),
    ("TJ", "TJK", "Tajikistan", "762", "🇹🇯", Some("Republic of Tajikistan")),
    ("TK", "TKL", "Tokelau", "772", "🇹🇰", None),
    ("TL", "TLS", "Timor-Leste", "626", "🇹🇱", Some("Democratic Republic of Timor-Leste")),
    ("TM", "TKM", "Turkmenistan", "795", "🇹🇲", None),
    ("TN", "TUN", "Tunisia", "788", "🇹🇳", Some("Republic of Tunisia")),
    ("TO", "TON", "Tonga", "776", "🇹🇴", Some("Kingdom of Tonga")),
    ("TR", "TUR", "Türkiye", "792", "🇹🇷", Some("Republic of Türkiye")),
    ("TT", "TTO", "Trinidad and Tobago", "780", "🇹🇹", Some("Republic of Trinidad and Tobago")),
    ("TV", "TUV", "Tuvalu", "798", "🇹🇻", None),
    ("TW", "TWN", "Taiwan, Province of China", "158", "🇹🇼", Some("Taiwan, Province of China")),
    ("TZ", "TZA", "Tanzania, United Republic of", "834", "🇹🇿", Some("United Republic of Tanzania")),
    ("UA", "UKR", "Ukraine", "804", "🇺🇦", None),
    ("UG", "UGA", "Uganda", "800", "🇺🇬", Some("Republic of Uganda")),
    ("UM", "UMI", "United States Minor Outlying Islands", "581", "🇺🇲", None),
    ("US", "USA", "United States", "840", "🇺🇸", Some("United States of America")),
    ("UY", "URY", "Uruguay", "858", "🇺🇾", Some("Eastern Republic of Uruguay")),
    ("UZ", "UZB", "Uzbekistan", "860", "🇺🇿", Some("Republic of Uzbekistan")),
    ("VA", "VAT", "Holy See (Vatican City State)", "336", "🇻🇦", None),
    ("VC", "VCT", "Saint Vincent and the Grenadines", "670", "🇻🇨", None),
    ("VE", "VEN", "Venezuela, Bolivarian Republic of", "862", "🇻🇪", Some("Bolivarian Republic of Venezuela")),
    ("VG", "VGB", "Virgin Islands, British", "092", "🇻🇬", Some("British Virgin Islands")),
    ("VI", "VIR", "Virgin Islands, U.S.", "850", "🇻🇮", Some("Virgin Islands of the United States")),
    ("VN", "VNM", "Viet Nam", "704", "🇻🇳", Some("Socialist Republic of Viet Nam")),
    ("VU", "VUT", "Vanuatu", "548", "🇻🇺", Some("Republic of Vanuatu")),
    ("WF", "WLF", "Wallis and Futuna", "876", "🇼🇫", None),
    ("WS", "WSM", "Samoa", "882", "🇼🇸", Some("Independent State of Samoa")),
    ("YE", "YEM", "Yemen", "887", "🇾🇪", Some("Republic of Yemen")),
    ("YT", "MYT", "Mayotte", "175", "🇾🇹", None),
    ("ZA", "ZAF", "South Africa", "710", "🇿🇦", Some("Republic of South Africa")),
    ("ZM", "ZMB", "Zambia", "894", "🇿🇲", Some("Republic of Zambia")),
    ("ZW", "ZWE", "Zimbabwe", "716", "🇿🇼", Some("Republic of Zimbabwe")),
];

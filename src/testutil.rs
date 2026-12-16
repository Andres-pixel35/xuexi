//! A small dictionary built from hand-written sources, for tests.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use flate2::Compression;
use flate2::write::GzEncoder;

use crate::dict::Dict;
use crate::setup::build::{self, Inputs};

const CEDICT: &str = "\
# test dictionary
一 一 [yi1] /one/single/
一些 一些 [yi1 xie1] /some; a few/
一起 一起 [yi1 qi3] /(in) the same place/together/
醫 医 [yi1] /medical/medicine; doctor/
衣 衣 [yi1] /clothes/
依 依 [yi1] /to depend on/
伊 伊 [Yi1] /surname Yi/
爱 爱 [ai4] /to love/affection/
愛 爱 [ai4] /to love/
愛好 爱好 [ai4 hao4] /to like; hobby/
愛人 爱人 [ai4 ren5] /spouse/CL:個|个[ge4]/
愛情 爱情 [ai4 qing2] /romance; love/
可愛 可爱 [ke3 ai4] /cute/
哎 哎 [ai1] /hey!/
哎呀 哎呀 [ai1 ya1] /interjection of wonder/
唉 唉 [ai4] /sigh/
矮 矮 [ai3] /low; short/
安 安 [an1] /calm/
喝 喝 [he1] /to drink/
喝 喝 [he4] /to shout/
和 和 [he2] /and/together with/
河 河 [he2] /river/
他 他 [ta1] /(third-person singular) he; him/
學 学 [xue2] /to learn; to study/
中文 中文 [Zhong1 wen2] /Chinese language/
我 我 [wo3] /I; me/
喜歡 喜欢 [xi3 huan5] /to like; to be fond of/
書 书 [shu1] /book/CL:本[ben3],冊|册[ce4]/
書 书 [Shu1] /abbr. for the Book of History/
本 本 [ben3] /root/measure word for books/
人 人 [ren2] /person/
行 行 [xing2] /to walk/
行 行 [hang2] /row/
銀行 银行 [yin2 hang2] /bank/
女兒 女儿 [nu:3 er2] /daughter/
綠 绿 [lu:4] /green/
";

const HANZI_CHARACTERS: &str = "official_no,char,usage_level,hsk_level,radical,strokes,total_strokes,stroke_order
1,一,1,2,一,1,1,1
2,爱,1,2,爫,10,10,3443451354
3,喝,1,2,口,12,12,1
4,和,1,2,禾,8,8,1
5,他,1,2,亻,5,5,1
6,学,1,2,子,8,8,1
7,书,1,2,乙,4,4,1
8,人,1,2,人,2,2,1
9,行,1,2,彳,6,6,1
10,朳,3,,,6,6,1
";

const HANZI_READINGS: &str = "char,pinyin,pinyin_numeric
一,yī,yi1
爱,ài,ai4
喝,hē,he1
喝,hè,he4
喝,yè,ye4
和,hé,he2
他,tā,ta1
学,xué,xue2
书,shū,shu1
人,rén,ren2
行,xíng,xing2
行,háng,hang2
朳,bā,ba1
";

const HANZI_GLOSSES: &str = "char,pinyin,pinyin_numeric,pos,pos_en,content,content_en,examples,source
一,yī,yi1,数词,numeral,一,one,[],HanziDict
爱,ài,ai4,动词,verb,爱,to love; to be fond of,[],HanziDict
爱,ài,ai4,名词,noun,爱,love; affection,[],HanziDict
爱,ài,ai4,动词,verb,爱,stint;grudge,[],zdic(汉典)
喝,hē,he1,动词,verb,喝,to drink,[],HanziDict
喝,hè,he4,动词,verb,喝,to shout; to cheer,[],HanziDict
喝,yè,ye4,形容词,adjective,喝,hoarse; choked,[],HanziDict
和,hé,he2,形容词,adjective,和,gentle; mild; kind,[],HanziDict
他,tā,ta1,代词,pronoun,他,he; him,[],HanziDict
书,shū,shu1,名词,noun,书,book,[],HanziDict
朳,bā,ba1,名词,noun,朳,a rake without teeth,[],HanziDict
";

const HSK_CHARACTERS: &str = "No.,级别,汉字
1,一级,爱
2,一级,一
3,一级,喝
4,一级,和
5,一级,他
6,一级,学
7,一级,书
8,一级,人
9,三级,行
";

const HSK_WORDS: &str = "No.,级别,词语,拼音,词性
1,一级,爱,ài,动
2,一级,一,yī,数
3,一级,喝,hē,动
4,一级,和1,hé,连、介
5,一级,他,tā,代
6,一级,学,xué,动
7,一级,书,shū,名
8,一级,一些,yìxiē,量
9,二级,一起,yìqǐ,副
10,二级,爱好,àihào,名、动
11,三级,爱人,àiren,名
12,四级,爱情,àiqíng,名
13,一级,我,wǒ,代
14,一级,喜欢,xǐhuan,动
15,一级,中文,Zhōngwén,名
16,三级,银行,yínháng,名
17,三级,可爱,kě’ài,形
18,五级,哎呀,āiyā,叹
19,三级,矮,ǎi,形
20,五级,依,yī,动
21,七-九级,行,háng,量
22,二级,女儿,nǚ’ér,名
";

fn unique_dir() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "xuexi_test_{}_{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A fresh empty folder under the system temp folder.
pub fn temp_dir() -> PathBuf {
    unique_dir()
}

/// The hand-written sources, written into `dir`. No sentences, strokes or radicals.
pub fn fixture_inputs(dir: &std::path::Path) -> Inputs {
    let write = |name: &str, text: &str| {
        let p = dir.join(name);
        fs::write(&p, text).unwrap();
        p
    };
    let cedict = dir.join("cedict.txt.gz");
    let mut gz = GzEncoder::new(fs::File::create(&cedict).unwrap(), Compression::fast());
    gz.write_all(CEDICT.as_bytes()).unwrap();
    gz.finish().unwrap();
    Inputs {
        hanzi_characters: write("characters.csv", HANZI_CHARACTERS),
        hanzi_readings: write("readings.csv", HANZI_READINGS),
        hanzi_glosses: write("glosses.csv", HANZI_GLOSSES),
        cedict,
        hsk_characters: write("hsk_chars.csv", HSK_CHARACTERS),
        hsk_words: write("hsk_words.csv", HSK_WORDS),
        sentences: None,
        strokes: None,
        unihan: None,
    }
}

pub fn fixture_path() -> &'static PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| {
        let dir = unique_dir();
        let inputs = fixture_inputs(&dir);
        let out = dir.join("dictionary.db");
        build::build(&inputs, &out).unwrap();
        out
    })
}

/// Opens the test dictionary (built once per test run) with an empty
/// progress database in memory.
pub fn dict() -> Dict {
    Dict::open(fixture_path(), None).unwrap()
}

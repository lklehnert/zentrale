use super::*;

fn file(rows: &[(&str, &[(usize, &str)])]) -> Vec<u8> {
    let mut result = Vec::new();
    for (n, (tag, fields)) in rows.iter().enumerate() {
        let mut line = [b' '; 80];
        line[..2].copy_from_slice(tag.as_bytes());
        line[74..].copy_from_slice(format!("{:06}", n + 1).as_bytes());
        for &(start, text) in *fields {
            for (i, c) in text.chars().enumerate() {
                line[start + i] = c as u8
            }
        }
        result.extend(line);
        result.extend(b"\r\n");
    }
    result
}

#[test]
fn preamble_oem_and_optional_tenth_of_a_cent() {
    let data = file(&[
        ("T0", &[]),
        ("70", &[(2, "Export")]),
        ("T1", &[(2, "Hinweis")]),
        ("T9", &[]),
        ("00", &[(10, "86L"), (62, "1122PPP0090")]),
        ("21", &[(2, "0202001"), (23, "00000950000"), (34, "mü")]),
        (
            "23",
            &[(2, "0202001"), (12, "0000000900"), (24, "000000855000")],
        ),
        ("25", &[(2, "Aushub")]),
        ("26", &[(5, "Aushub f\u{81}r Baugrube")]),
        (
            "99",
            &[(2, "000000855000"), (21, "1900"), (25, "000001017450")],
        ),
    ]);
    let bill = Bill::read(&data).unwrap();
    assert_eq!(
        (
            bill.phase.as_str(),
            bill.net.as_str(),
            bill.vat.as_str(),
            bill.gross.as_str()
        ),
        ("86", "0000008550.00", "19.00", "0000010174.50")
    );
    assert_eq!(bill.rows.len(), 1);
    let r = &bill.rows[0];
    assert_eq!(r.title, "Aushub");
    assert_eq!(r.desc, "Aushub für Baugrube");
    assert_eq!(r.oz, "02.02.001");
    assert_eq!(r.unit, "m³");
    assert_eq!(r.price, "00000009.00");
    assert_eq!(r.amount, bill.net);
    for bad in [
        &data[..3 * 82],
        b"70bad\r\n",
        &[&data[..82], b"70bad\r\n"].concat(),
    ] {
        assert!(Bill::read(&[bad, &data[4 * 82..]].concat()).is_none());
    }
}

#[test]
fn hierarchy_addresses_and_rtf() {
    for phase in ["81", "82", "83"] {
        let mut rows: Vec<(&str, &[(usize, &str)])> = vec![
            ("00", &[]),
            ("03", &[(2, "Stadt Musterhausen")]),
            ("04", &[(2, "Müller GmbH")]),
            ("11", &[(2, "01")]),
            ("11", &[(2, "0102")]),
            ("21", &[(2, "01020010A"), (23, "00000012500"), (34, "m²")]),
            ("25", &[(2, "Wände einrüsten")]),
            ("26", &[(5, "Anschlüsse schützen.")]),
        ];
        let header = [(10, phase), (62, "1122PPPPI")];
        rows[0].1 = &header;
        if phase == "82" {
            rows.push((
                "23",
                &[(2, "01020010A"), (12, "00000012340"), (24, "000000015425")],
            ))
        }
        let doc = Bill::read(&file(&rows)).unwrap();
        assert_eq!(doc.phase, phase);
        assert_eq!(doc.parties[1].1, ["Müller GmbH"]);
        assert!(doc.rows[0].kind == Kind::Group);
        let r = &doc.rows[2];
        assert_eq!(r.oz, "01.02.0010A");
        assert_eq!(r.title, "Wände einrüsten");
        assert_eq!(r.qty, "00000012.500");
        assert_eq!(r.unit, "m²");
        assert_eq!(r.desc, "Anschlüsse schützen.");
        if phase == "82" {
            assert_eq!(r.price, "00000012.340");
            assert_eq!(r.amount, "0000000154.25")
        } else {
            assert!(r.price.is_empty())
        }
        let data=r"#begin[GAEB]1 #begin[Vergabe]3[DP]PHASE[end]
        #begin[AG]#begin[Adresse][Name1]Schulamt[end][Strasse]Talweg 7[end][PLZ]01234[end][Ort]Musterstadt[end]#end[Adresse]#end[AG]
        #begin[LV]#begin[LVInfo]#begin[LVGlied][Typ]LVStufe[end][Laenge]2[end]#end[LVGlied]#end[LVInfo]
        #begin[LVBereich][OZ]01[end]#begin[Position][OZ]010010[end]
        #begin[Beschreibung][Kurztext]{\rtf1\ansi Z\'e4une}[end]
        [Langtext]{\rtf1\ansi Abbauen.\par {\object IGNORE}Entsorgen.}[end]#end[Beschreibung]
        #end[Position]#end[LVBereich]#end[LV]#end[Vergabe]#end[GAEB]9|15".replace("PHASE",phase);
        let doc = Bill::read(data.as_bytes()).unwrap();
        assert_eq!(doc.format, "GAEB 2000");
        assert_eq!(doc.phase, phase);
        assert_eq!(
            doc.parties[0].1,
            ["Schulamt", "Talweg 7", "01234 Musterstadt"]
        );
        let r = &doc.rows[1];
        assert_eq!(r.oz, "01.0010");
        assert_eq!(r.title, "Zäune");
        assert_eq!(r.desc, "Abbauen.\nEntsorgen.");
        assert!(Bill::read(data.replace("#end[LV]", "").as_bytes()).is_none());
    }
}

#[test]
fn exact_amounts() {
    assert_eq!(
        number("+0001234567890123456789.01400", Some("EUR"), true),
        "+1.234.567.890.123.456.789,014\u{a0}€"
    );
    assert_eq!(number("0.00", None, false), "0");
    assert_eq!(number("0.00", Some("USD"), false), "0.00\u{a0}USD");
    assert_eq!(number("", Some("EUR"), true), "");
}

#[test]
fn award_totals_and_group_names_in_files_from_ava_exporters() {
    let data = file(&[
        ("00", &[(10, "86L"), (62, "1122PPP0090")]),
        ("11", &[(2, "01")]),
        ("12", &[(2, "Gebäude")]),
        ("31", &[(2, "01")]),
        ("32", &[(2, "01"), (12, "000000080000")]),
        (
            "99",
            &[(2, "000000080000"), (21, "1900"), (25, "000000095200")],
        ),
    ]);
    let doc = Bill::read(&data).unwrap();
    assert_eq!(doc.rows[0].title, "Gebäude");
    assert_eq!(
        number(&doc.rows[0].amount, Some("EUR"), true),
        "800,00\u{a0}€"
    );
    assert_eq!(number(&doc.gross, None, true), "952");

    let data = b"#begin[GAEB] #begin[Vergabe][DP]86[end] #begin[LV]
        #begin[LVInfo][Summe]800[end][USt]19[end][SummeBrutto]952[end]#end[LVInfo]
        #begin[LVBereich][OZ]01[end][BezTx]Geb\xe4ude[end][SummeNachNL]800[end]#end[LVBereich]
        #end[LV]#end[Vergabe]#end[GAEB]1|2";
    let doc = Bill::read(data).unwrap();
    assert_eq!(doc.rows[0].title, "Gebäude");
    assert_eq!(doc.rows[0].amount, "800");
    assert_eq!(
        (doc.net.as_str(), doc.vat.as_str(), doc.gross.as_str()),
        ("800", "19", "952")
    );
}

#[test]
fn xml_award_renders_only_safe_text_and_raster_images() {
    let data = br#"<?xml version="1.0" encoding="utf-8"?>
    <g:GAEB xmlns:g="http://www.gaeb.de/GAEB_DA_XML/DA86/3.2" xmlns:x="http://www.w3.org/1999/xhtml">
      <g:PrjInfo><g:NamePrj>Testbau</g:NamePrj></g:PrjInfo>
      <g:Award>
        <g:DP>86</g:DP>
        <g:AwardInfo><g:ContrNo>A-7</g:ContrNo><g:BidDate>2027-01-03</g:BidDate></g:AwardInfo>
        <g:BoQ>
          <g:BoQInfo><g:Totals><g:TotalNet>50</g:TotalNet><g:VAT>19</g:VAT><g:TotalGross>59.50</g:TotalGross></g:Totals></g:BoQInfo>
          <g:BoQBody>
            <g:Remark><g:Description><g:CompleteText><g:ComplTSA>No</g:ComplTSA>
                <g:OutlTxt>Hinweis</g:OutlTxt><g:DetailTxt>Lieferung</g:DetailTxt>
            </g:CompleteText></g:Description></g:Remark>
            <g:BoQCtgy RNoPart="01">
              <g:LblTx>Rohbau</g:LblTx>
              <g:Itemlist>
                <g:Item RNoPart="001">
                  <g:Qty>2</g:Qty><g:QU>m</g:QU><g:UP>25</g:UP><g:IT>50</g:IT><g:PriceBasis>2</g:PriceBasis>
                  <g:CostApproach Key="Material"><g:Value>10</g:Value></g:CostApproach>
                  <g:Description><g:CompleteText>
                    <g:OutlTxt><x:span>Aushub</x:span></g:OutlTxt>
                    <g:DetailTxt><x:p><x:b>Sand</x:b><x:br/>Kies &amp; Beton</x:p>
                      <x:script>skip-me</x:script><g:Image Type="image/png" Encoding="base64" Alt="Skizze">YWJj</g:Image>
                      <x:table><x:tr><x:th>Tiefe</x:th><x:td>2 m</x:td></x:tr></x:table>
                    </g:DetailTxt>
                  </g:CompleteText></g:Description>
                </g:Item>
                <x:Item RNoPart="002"/>
              </g:Itemlist>
            </g:BoQCtgy>
          </g:BoQBody>
        </g:BoQ>
      </g:Award>
    </g:GAEB>"#;
    let bytes = [b"\xef\xbb\xbf".as_slice(), data].concat();
    let doc = Bill::read(&bytes).unwrap();
    assert_eq!(doc.format, "GAEB DA XML 3.2");
    assert_eq!(doc.project, "Testbau");
    assert_eq!(doc.gross, "59.50");
    assert_eq!(doc.reference, "A-7");
    assert_eq!(doc.dates, [("Angebotsfrist", "2027-01-03".into())]);
    assert_eq!(doc.rows.len(), 3);
    assert_eq!(doc.rows[0].title, "Hinweis");
    assert_eq!(doc.rows[0].desc, "Lieferung");
    let item = &doc.rows[2];
    assert_eq!(
        (&*item.oz, &*item.title, &*item.basis),
        ("01.001", "Aushub", "2")
    );
    assert_eq!(item.costs[0][0], "Material");
    assert_eq!(item.desc, "Sand\nKies & Beton\nSkizze\nTiefe, 2 m");
    assert!(matches!(&item.rich[0], rich::Part::Text(block) if block.spans[0].1.strong));
    assert!(
        matches!(&item.rich[1], rich::Part::Image {mime: "image/png", bytes, ..} if bytes == b"abc")
    );
    assert!(Bill::read(&[b"<!DOCTYPE GAEB>".as_slice(), data].concat()).is_none());
}

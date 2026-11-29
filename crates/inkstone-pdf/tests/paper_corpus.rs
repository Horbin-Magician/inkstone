//! Opt-in end-to-end checks for text PDFs from different disciplines and publishers.
//! Place arXiv:1706.03762, arXiv:1602.03837 and DOI:10.1007/s10546-026-00985-6
//! in INKSTONE_PDF_CORPUS under the names below. INKSTONE_PDF_COMPONENTS points
//! to the local components directory; the test executable uses the app's PDFium library.
use anyhow::{Context, Result, ensure};
use inkstone_pdf::{ParseOptions, convert};
use std::path::PathBuf;

#[test]
#[ignore = "requires external paper corpus, PDFium and local extraction models"]
fn verify_independent_papers_without_title_metadata() -> Result<()> {
    let corpus = PathBuf::from(std::env::var_os("INKSTONE_PDF_CORPUS").context("missing corpus")?);
    let components =
        PathBuf::from(std::env::var_os("INKSTONE_PDF_COMPONENTS").context("missing components")?);
    let cases: &[(&str, &[&str])] = &[
        (
            "attention.pdf",
            &[
                "Attention Is All You Need",
                "Ashish Vaswani∗ · Noam Shazeer∗ · Niki Parmar∗ · Jakob Uszkoreit∗",
                "Llion Jones∗ · Aidan N. Gomez∗† · Łukasz Kaiser∗",
                "Illia Polosukhin∗‡",
                "† Work performed",
                "‡ Work performed",
                "Model Architecture",
                "keys of dimension d~k~, and values of dimension d~v~.",
                "components of q and k are independent",
                "Position-wise Feed-Forward Networks",
                "β₁ = 0.9, β₂ = 0.98 and ϵ = 10⁻⁹.",
                "Conclusion",
                "References",
            ],
        ),
        (
            "gravity.pdf",
            &[
                "Observation of Gravitational Waves from a Binary Black Hole Merger",
                r"B. P. Abbott et al.\*",
                "strain of 1.0 × 10⁻²¹.",
                "I. INTRODUCTION",
                r"\* Full author list given",
                "GW150914",
                "probability < 2 × 10⁻⁶ of observing",
                "< 2 × 10⁻⁷, corresponding",
                "VI. SOURCE DISCUSSION",
                "λ_{g} > 10^{13}$ km,",
                "m_{g} < 1.2 × 10^{-22}$ eV",
                "c<sup>2</sup>. This improves",
            ],
        ),
        (
            "boundary-layer.pdf",
            &[
                "## Abstract",
                "0 m s⁻¹",
                "km³",
                "source of radius r′",
                r"\sigma_{z}=\alpha(r-r')^{\beta}",
                r"where $\Gamma$ is the Gamma function",
                "References",
            ],
        ),
    ];
    for &(name, excerpts) in cases {
        let staged = tempfile::tempdir()?;
        let doc = convert(
            &corpus.join(name),
            &components,
            staged.path(),
            &ParseOptions {
                layout: true,
                tables: true,
                ocr: false,
                formulas: true,
            },
            None,
            |_| Ok(()),
            || Ok(()),
        )?;
        let mut remaining = doc.markdown();
        for excerpt in excerpts {
            remaining = remaining
                .split_once(excerpt)
                .with_context(|| format!("{name}: missing or out of order: {excerpt}"))?
                .1;
        }
        ensure!(
            doc.figures().any(|(_, name)| name.starts_with("formula_")),
            "{name}: missing formula assets"
        );
    }
    Ok(())
}

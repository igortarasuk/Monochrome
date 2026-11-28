//! Effects for documents shown rendered instead of edited: PDF open, draw and upload to the
//! renderer, and the parse and link check of a markdown preview.

use std::collections::HashSet;
use std::sync::Arc;

use iced::Task;

use super::Jobs;
use crate::views::repo::model::{self, PreviewJob};
use crate::views::repo::{Msg, jobs};
use model::Msg as M;

pub(super) fn keep_pdfs(j: &Jobs<'_>, keep: HashSet<String>) -> Task<Msg> {
    j.with_session(move |s| jobs::keep_pdfs(s, &keep), Msg::PdfsKept)
}

pub(super) fn open_pdf(j: &Jobs<'_>, rel: String) -> Task<Msg> {
    let r2 = rel.clone();
    j.with_session(
        move |s| jobs::open_pdf(s, &r2),
        move |r| {
            let r = r.unwrap_or_else(|| Err("the job was lost".into()));
            M::PdfOpened(rel, r).into()
        },
    )
}

pub(super) fn draw_pdf(j: &Jobs<'_>, rel: String, page: usize, scale: f32) -> Task<Msg> {
    let r2 = rel.clone();
    j.with_session(
        move |s| jobs::draw_pdf(s, &r2, page, scale),
        move |r| {
            let r = r.unwrap_or_else(|| Err("the job was lost".into()));
            M::PdfDrawn(rel, page, scale, r).into()
        },
    )
}

pub(super) fn alloc_pdf(
    rel: String,
    page: usize,
    handle: iced::widget::image::Handle,
) -> Task<Msg> {
    let id = handle.id();
    iced_runtime::image::allocate(handle).map(move |r| {
        let r = r.map_err(|e| e.to_string());
        M::PdfAllocated(rel.clone(), page, id, r).into()
    })
}

pub(super) fn preview_parse(j: &Jobs<'_>, work: PreviewJob) -> Task<Msg> {
    let (rel, version) = (work.rel.clone(), work.version);
    j.run(
        move || work.run(),
        move |doc| {
            let doc = doc.map(Arc::new);
            M::Preview(model::PreviewMsg::Parsed { rel, version, doc }).into()
        },
    )
}

pub(super) fn preview_check(j: &Jobs<'_>, rel: String, target: String) -> Task<Msg> {
    let t2 = target.clone();
    j.with_session(
        move |s| s.root.join(&t2).is_file(),
        move |file| {
            let file = file.unwrap_or(false);
            M::Preview(model::PreviewMsg::Checked { rel, target, file }).into()
        },
    )
}

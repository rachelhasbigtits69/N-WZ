//! `/memory`: process memory, detail and top processes from the last sample. `deep`: extra `MEM_DEEP_STATS` rows;
//! `memory_view`: one of the three views; `memory`, `memory_press`: command and buttons.

use std::sync::Arc;

use rmlx_types::{Actor, ChatRef, OptionValue, Settings};

use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::ui::format::{bar, decimal, share, size};
use crate::ui::menu::{button, close, close_button, send_menu};
use crate::ui::render::{Rendered, Tr};

async fn deep(ctx: &Ctx, tr: &Tr, actor: &Actor, chat: ChatRef) -> Vec<(String, String)> {
    let label = |key: &str| tr.get(&format!("memory.{key}"), &[]);
    let mut extra = Vec::with_capacity(4);
    if let Some((clients, sessions)) = ctx.sessions.counts() {
        extra.push((label("clients"), clients.to_string()));
        extra.push((label("sessions"), sessions.to_string()));
    }
    if let Ok(plugins) = ctx.core.plugins_list(actor, Some(chat)).await {
        extra.push((label("plugins"), plugins.len().to_string()));
    }
    let dir = ctx.data.join("files");
    let files = match tokio::task::spawn_blocking(move || rmlx_tools::files::walk(&dir)).await {
        Ok(Ok(files)) => files.len(),
        _ => 0,
    };
    extra.push((label("files"), files.to_string()));
    extra
}

async fn memory_view(
    ctx: &Ctx,
    tr: &Tr,
    actor: &Actor,
    chat: ChatRef,
    view: &str,
) -> Result<Option<Rendered>, HandlerError> {
    let s = ctx.stats.latest();
    let m = |key: &str| tr.get(&format!("memory.{key}"), &[]);
    let refresh = || button(m("refresh"), "memory", view, "");
    let back = || button(tr.get("menu.back", &[]), "memory", "main", "");
    let close = || close_button(tr, "memory");
    let r = match view {
        "main" => {
            let (used, free) = (share(s.ram_used, s.ram_total), s.ram_total.saturating_sub(s.ram_used));
            let of = [("used", &*size(s.swap_used)), ("total", &size(s.swap_total))];
            let swap = (s.swap_total > 0).then(|| (m("swap"), tr.get("memory.of", &of)));
            let ram = [(m("free"), size(free)), (m("instance"), size(s.ram_total)), (m("peak"), size(s.peak_rss))];
            let r = Rendered::title(m("main.title"))
                .about(tr.get("memory.resident", &[("size", &size(s.rss))]))
                .plain("\n")
                .code(format!("❯ {}", bar(used)))
                .plain(" ")
                .bold(format!("{}%", decimal(used, 1)))
                .fields(ram.into_iter().chain(swap));
            let views =
                [button(m("detail.button"), "memory", "detail", ""), button(m("top.button"), "memory", "top", "")];
            r.row(views.into_iter().flatten()).row(refresh().into_iter().chain(close()))
        }
        "detail" => {
            let tasks = ctx.core.list(actor, Some(chat), true).await?.len();
            let mut list = vec![(m("tasks"), tasks.to_string()), (m("events"), ctx.core.events_queued().to_string())];
            if ctx.config.get("MEM_DEEP_STATS") == Some(OptionValue::Bool(true)) {
                list.extend(deep(ctx, tr, actor, chat).await);
            }
            Rendered::title(m("detail.title")).fields(list).row(back().into_iter().chain(close()))
        }
        "top" => {
            let mut top = s.top.clone();
            top.sort_by(|a, b| b.mem.total_cmp(&a.mem));
            let title = Rendered::title(m("top.title"));
            let r = if top.is_empty() {
                title.note(m("top.none"))
            } else {
                title.about(m("top.about")).fields(top.iter().enumerate().map(|(i, p)| {
                    let args = [("ram", &*format!("{:.1}", p.mem)), ("pid", &p.pid.to_string())];
                    let value = Rendered::new().code(p.name.as_str()).plain("  ");
                    ((i + 1).to_string(), value.plain(tr.get("memory.process", &args)))
                }))
            };
            r.row(refresh()).row(back().into_iter().chain(close()))
        }
        _ => return Ok(None),
    };
    Ok(Some(r))
}

pub fn memory(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let view = memory_view(&ctx, &call.tr, &call.actor, call.message.at.chat, "main").await?;
        if let Some(view) = view {
            send_menu(&ctx, &call, "memory", Some(call.actor.user), &view).await?;
        }
        Ok(())
    })
}

pub fn memory_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
        let at = press.callback.message;
        if press.data.action() == "close" {
            return close(&ctx, &press).await;
        }
        if let Some(view) = memory_view(&ctx, &press.tr, &press.actor, at.chat, press.data.action()).await? {
            ctx.transport.edit(at, &view).await?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::{memory, memory_press};
    use crate::testing::{Harness, OWNER, call, press, run, sent};

    const USER: i64 = 7;

    #[tokio::test]
    async fn the_three_memory_views() {
        let h = Harness::new("").await;
        memory(h.ctx.clone(), call(&h, OWNER, "memory", "").await).await.unwrap();
        let [main] = &h.fake.take()[..] else { panic!() };
        let (at, main) = sent(main);
        let at = *at;
        insta::assert_snapshot!("stats_memory_main", main);
        for view in ["detail", "top"] {
            run(&h.ctx, memory_press, press(&h, OWNER, at, &format!("memory:{view}")).await.unwrap()).await;
            insta::assert_snapshot!(format!("stats_memory_{view}"), sent(&h.fake.take()[1]).1);
        }
        run(&h.ctx, memory_press, press(&h, OWNER, at, "memory:main").await.unwrap()).await;
        assert_eq!(sent(&h.fake.take()[1]).1, main, "Back");
        assert!(press(&h, USER, at, "memory:main").await.is_err(), "another user's press");
    }

    #[tokio::test]
    async fn the_detail_view_with_deep_stats() {
        let h = Harness::new("MEM_DEEP_STATS = true").await;
        memory(h.ctx.clone(), call(&h, OWNER, "memory", "").await).await.unwrap();
        let at = *sent(&h.fake.take()[0]).0;
        run(&h.ctx, memory_press, press(&h, OWNER, at, "memory:detail").await.unwrap()).await;
        insta::assert_snapshot!("stats_memory_detail_deep", sent(&h.fake.take()[1]).1);
    }
}

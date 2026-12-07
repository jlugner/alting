use alting_protocol::{
    ChannelId, EventEnvelope, InteractivePromptView, MessageId, PrincipalId, WakeTrigger,
};
use tokio::sync::broadcast;

#[derive(Debug, Clone)]
pub enum HubItem {
    Durable(EventEnvelope),
    Activity {
        principal_id: PrincipalId,
        channel_id: ChannelId,
        thread_root_id: Option<MessageId>,
        status: Option<String>,
    },
    WakeTrigger {
        target_agent_id: PrincipalId,
        trigger: WakeTrigger,
    },
    PromptResolved {
        prompt: InteractivePromptView,
    },
    ClientRelease {
        tag: String,
    },
}

#[derive(Debug, Clone)]
pub struct Hub {
    tx: broadcast::Sender<HubItem>,
}

impl Hub {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self { tx }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<HubItem> {
        self.tx.subscribe()
    }

    pub fn publish_event(&self, event: EventEnvelope) {
        let _ = self.tx.send(HubItem::Durable(event));
    }

    pub fn publish_activity(
        &self,
        principal_id: PrincipalId,
        channel_id: ChannelId,
        thread_root_id: Option<MessageId>,
        status: Option<String>,
    ) {
        let _ = self.tx.send(HubItem::Activity {
            principal_id,
            channel_id,
            thread_root_id,
            status,
        });
    }

    pub fn publish_wake(&self, target_agent_id: PrincipalId, trigger: WakeTrigger) {
        let _ = self.tx.send(HubItem::WakeTrigger {
            target_agent_id,
            trigger,
        });
    }

    pub fn publish_prompt_resolved(&self, prompt: InteractivePromptView) {
        let _ = self.tx.send(HubItem::PromptResolved { prompt });
    }

    pub fn publish_client_release(&self, tag: String) {
        let _ = self.tx.send(HubItem::ClientRelease { tag });
    }
}

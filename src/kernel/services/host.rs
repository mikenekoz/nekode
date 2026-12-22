use crate::core::service::Result as ServiceResult;
use crate::core::wakeup::{WakeupSender, WakingSender};
use crate::core::{Service, ServiceRegistry};
use crate::kernel::Action;
use std::sync::mpsc::{channel, Receiver};

/// 各个服务的家，以及它们发来的动作。
pub struct KernelServiceHost {
    registry: ServiceRegistry,
    context: KernelServiceContext,
    actions: Receiver<Action>,
}

/// 交给服务的一头：从任何线程都能派发动作。
#[derive(Clone)]
pub struct KernelServiceContext {
    actions: WakingSender<Action>,
}

impl KernelServiceHost {
    pub fn new(wakeup: Option<WakeupSender>) -> Self {
        let (sender, actions) = channel();
        let context = KernelServiceContext {
            actions: WakingSender::new(sender, wakeup),
        };
        Self {
            registry: ServiceRegistry::new(),
            context,
            actions,
        }
    }

    pub fn context(&self) -> KernelServiceContext {
        self.context.clone()
    }

    pub fn register<S: Service + 'static>(&mut self, service: S) -> ServiceResult<()> {
        self.registry.register(service)
    }

    pub fn get<S: Service + 'static>(&self) -> Option<&S> {
        self.registry.get::<S>()
    }

    pub fn get_mut<S: Service + 'static>(&mut self) -> Option<&mut S> {
        self.registry.get_mut::<S>()
    }

    /// 服务发来的下一个动作。
    pub fn next_action(&self) -> Option<Action> {
        self.actions.try_recv().ok()
    }
}

impl KernelServiceContext {
    pub fn dispatch(&self, action: Action) {
        self.actions.send(action);
    }
}

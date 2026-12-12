//! Session lifecycle and bounded event processing. The caller owns UI updates.
use super::*;

impl State {
    pub(super) fn switch_vault(&mut self, root: Option<PathBuf>, generation: u64) -> bool {
        if self.root != root || self.generation != generation {
            self.review = None;
            self.run.take();
            if let Some(cancel) = self.applying.take() {
                cancel.cancel();
            }
            if matches!(
                self.session().state,
                RunState::Preparing | RunState::Requesting | RunState::Reading | RunState::Applying
            ) {
                self.session_mut().state = RunState::Interrupted;
            }
            self.persist();
            self.root = root.clone();
            self.generation = generation;
            self.selected = 0;
            self.scope = 0;
            match root
                .as_ref()
                .map(|root| self.writer.load(&app_dir(), root))
                .transpose()
            {
                Ok(sessions) => {
                    self.sessions = sessions.unwrap_or_default();
                    self.persistence_error = false;
                }
                Err(error) => {
                    self.sessions.clear();
                    self.error = error.to_string();
                    self.persistence_error = true;
                }
            }
            if self.sessions.is_empty() {
                self.sessions.push(Arc::default());
            }
            return true;
        }
        false
    }
    pub(super) fn poll_run(&mut self) -> bool {
        let mut events = vec![];
        let mut finished = false;
        if let Some(run) = &self.run {
            if run.generation != self.generation || Some(&run.vault) != self.root.as_ref() {
                run.cancel.cancel();
                finished = true;
            } else if run.cancel.cancelled() {
                events.push(AgentEvent::State(RunState::Cancelled));
                finished = true;
            } else {
                for _ in 0..128 {
                    match run.events.try_recv() {
                        Ok(AgentEvent::Finished) => {
                            finished = true;
                            break;
                        }
                        Ok(event) => events.push(event),
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            finished = true;
                            break;
                        }
                    }
                }
            }
        }
        let changed = !events.is_empty() || finished;
        for event in events {
            match event {
                AgentEvent::State(state) => {
                    if state == RunState::Requesting {
                        self.session_mut().usage = None;
                    }
                    self.session_mut().state = state;
                }
                AgentEvent::Text(text) => {
                    if let Some(message) = self.session_mut().messages.last_mut() {
                        message.text.push_str(&text);
                    }
                }
                AgentEvent::Tool { name, result } => self.session_mut().tools.push((name, result)),
                AgentEvent::Sources(sources) => {
                    let session = self.session_mut();
                    for source in sources {
                        if !session.sources.iter().any(|s| s.id == source.id) {
                            session.sources.push(source);
                        }
                    }
                }
                AgentEvent::Proposal(changes, previews) => {
                    self.session_mut().proposals.push(Proposal {
                        previews,
                        changes,
                        status: ProposalStatus::Pending,
                        report: None,
                    })
                }
                AgentEvent::Usage(usage) => {
                    if let Some(reply) = self.session_mut().messages.last_mut() {
                        reply.requests.push(usage);
                    }
                }
                AgentEvent::Error(error) => self.error = error,
                AgentEvent::Probe => self.error = PROBE_OK.into(),
                AgentEvent::Finished => (),
            }
        }
        if finished {
            if matches!(
                self.session().state,
                RunState::Preparing | RunState::Requesting | RunState::Reading
            ) {
                self.session_mut().state = RunState::Interrupted;
                self.error = "执行已中断；保留现有输出，不自动重发请求".into();
            }
            self.run.take();
            self.persist();
        }
        if changed && self.last_checkpoint.elapsed() >= Duration::from_secs(1) {
            self.persist();
        }
        changed
    }
}

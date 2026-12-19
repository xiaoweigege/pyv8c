use super::{Documents, Dom, Plan, Response, Result, Tree};

pub(crate) enum Command<'a> {
    Root,
    RetireFrame(u64),
    Attach(u64, u64),
    Lookup(u64),
    Detach,
    Navigate(&'a str, u64),
    Frame(u64, Option<&'a str>),
    Received(u64, Response<'a>),
    Commit(u64),
    Replace(u64, u64),
    Reset,
    ChildRealms,
    Abort(u64),
}
impl Tree {
    pub fn apply(
        &mut self,
        dom: &Dom,
        docs: &mut Documents,
        realm: u64,
        cmd: Command<'_>,
        now: u64,
    ) -> Result<Plan> {
        use Command::*;
        match cmd {
            Root => {
                self.root(realm);
                Ok(Plan::default())
            }
            RetireFrame(node) => Ok(self.retire_frame(node)),
            Attach(node, next) => self.attach(dom, realm, node, next),
            Lookup(node) => Ok(self.lookup(node)),
            Detach => {
                self.detach(docs, realm)?;
                Ok(Plan::default())
            }
            Navigate(url, deadline) => self.navigate(realm, url, deadline),
            Frame(node, attr) => self.frame(dom, docs, node, attr),
            Received(seq, response) => self.response(docs, realm, seq, response),
            Commit(seq) => self.commit(dom, realm, seq, now),
            Replace(seq, next) => self.replace(realm, seq, next),
            Reset => self.reset(realm),
            ChildRealms => Ok(Plan {
                children: self.child_realms(realm),
                ..Default::default()
            }),
            Abort(seq) => self.abort(docs, realm, seq),
        }
    }
}

//! Downloads through the `EqSource` of `Native.kt`.

use headstage_eq_store::{Fetch, FetchError};
use jni::errors::Result;
use jni::objects::{GlobalRef, JByteArray, JObject, JString, JThrowable};
use jni::{JNIEnv, JavaVM};

pub struct Source {
    vm: JavaVM,
    object: GlobalRef,
}

impl Source {
    pub fn new(env: &JNIEnv, source: &JObject) -> Result<Self> {
        Ok(Self {
            vm: env.get_java_vm()?,
            object: env.new_global_ref(source)?,
        })
    }

    fn call(&self, env: &mut JNIEnv, url: &str) -> Result<Vec<u8>> {
        let url = env.new_string(url)?;
        let answer = env.call_method(
            &self.object,
            "fetch",
            "(Ljava/lang/String;)[B",
            &[(&url).into()],
        )?;
        env.convert_byte_array(JByteArray::from(answer.l()?))
    }
}

impl Fetch for Source {
    fn fetch(&self, url: &str) -> std::result::Result<Vec<u8>, FetchError> {
        let mut env = self
            .vm
            .attach_current_thread()
            .map_err(|e| no(&e.to_string()))?;
        self.call(&mut env, url).map_err(|error| {
            // Without a pending exception it is null.
            let thrown = env.exception_occurred();
            // First of all: nothing else may be called before.
            let _ = env.exception_clear();
            let words = match thrown {
                Ok(thrown) if !thrown.is_null() => words(&mut env, &thrown),
                _ => Some(error.to_string()),
            };
            no(words.as_deref().unwrap_or_default())
        })
    }
}

fn no(why: &str) -> FetchError {
    let why = why.trim().trim_end_matches('.');
    FetchError(if why.is_empty() { "it broke off" } else { why }.into())
}

/// The message of an exception, if it has one.
fn words(env: &mut JNIEnv, thrown: &JThrowable) -> Option<String> {
    let message = env.call_method(thrown, "getMessage", "()Ljava/lang/String;", &[]);
    let Ok(message) = message.and_then(|m| m.l()) else {
        let _ = env.exception_clear();
        return None;
    };
    env.get_string(&JString::from(message))
        .ok()
        .map(String::from)
}

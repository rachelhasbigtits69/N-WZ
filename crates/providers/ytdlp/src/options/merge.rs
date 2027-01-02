//! The provider's base yt-dlp options and the task's over them. `base`: defaults; `merge`: task keys override one at a
//! time.

use rmlx_types::py_literal::PyValue;

use super::Dict;

pub(crate) fn base(playlist: bool, thumbnail: bool) -> Dict {
    let mut dict: Dict = [
        ("usenetrc", PyValue::Bool(true)),
        ("allow_multiple_video_streams", PyValue::Bool(true)),
        ("allow_multiple_audio_streams", PyValue::Bool(true)),
        ("allow_playlist_files", PyValue::Bool(true)),
        ("overwrites", PyValue::Bool(true)),
        ("writethumbnail", PyValue::Bool(thumbnail)),
        ("trim_file_name", PyValue::Int(220)),
        ("fragment_retries", PyValue::Int(10)),
        ("retries", PyValue::Int(10)),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    if playlist {
        dict.push(("ignoreerrors".into(), PyValue::Bool(true)));
    }
    dict
}

pub(crate) fn merge(mut dict: Dict, task: &[(String, PyValue)]) -> Dict {
    for (key, value) in task {
        match dict.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = value.clone(),
            None => dict.push((key.clone(), value.clone())),
        }
    }
    dict
}

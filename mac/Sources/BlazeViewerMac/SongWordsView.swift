// What's said in a podcast or another recording while it plays (task #305): between its cover and its waveform,
// switched on and off with C. The core knows the words, their time and their place (`song_words.rs`).

import SwiftUI

struct SongWords: Equatable {
    /// A line or two, or nothing while nobody speaks.
    var text: String
    var height: CGFloat
    /// Above the window's bottom.
    var bottom: CGFloat
    var font: CGFloat
}

struct SongWordsView: View {
    let words: SongWords

    var body: some View {
        Text(words.text)
            .font(.system(size: words.font, weight: .semibold))
            .multilineTextAlignment(.center)
            .lineLimit(2)
            .minimumScaleFactor(0.5)
            // A cover that's zoomed in reaches under them.
            .shadow(color: Color(nsColor: .windowBackgroundColor).opacity(0.8), radius: 3)
            .padding(.horizontal, 24)
            .frame(maxWidth: 900)
            .frame(height: words.height)
            .padding(.bottom, words.bottom)
    }
}

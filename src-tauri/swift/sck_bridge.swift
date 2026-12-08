import Foundation
import ScreenCaptureKit
import CoreMedia
import AVFoundation
import CoreGraphics

public typealias SCKAudioCallback = @convention(c) (UnsafePointer<Float>, Int32) -> Void

final class SCKRecorder: NSObject, SCStreamOutput, SCStreamDelegate {
    private var stream: SCStream?
    private let callback: SCKAudioCallback
    private let queue = DispatchQueue(label: "com.plamigo.sck", qos: .userInteractive)
    private var interleavedBuffer = [Float]()
    
    init(callback: @escaping SCKAudioCallback) {
        self.callback = callback
        super.init()
    }
    
    func start(completion: @escaping (Bool) -> Void) {
        SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: false) { [weak self] content, error in
            guard let self = self, let content = content, error == nil else {
                print("[SCK Bridge] Failed to get shareable content: \(String(describing: error))")
                completion(false)
                return
            }
            
            guard let display = content.displays.first else {
                print("[SCK Bridge] No display found")
                completion(false)
                return
            }
            
            let filter = SCContentFilter(display: display, excludingApplications: [], exceptingWindows: [])
            let config = SCStreamConfiguration()
            config.capturesAudio = true
            config.sampleRate = 48000
            config.channelCount = 2
            if #available(macOS 13.0, *) {
                config.excludesCurrentProcessAudio = true
            }
            // ScreenCaptureKit audio engine requires an active video stream to clock sample buffers
            config.width = 120
            config.height = 80
            config.minimumFrameInterval = CMTime(value: 1, timescale: 30)
            
            let stream = SCStream(filter: filter, configuration: config, delegate: self)
            self.stream = stream
            
            do {
                // Must attach screen output so the display clock triggers audio packets
                try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: self.queue)
                try stream.addStreamOutput(self, type: .audio, sampleHandlerQueue: self.queue)
            } catch {
                print("[SCK Bridge] Failed to add stream output: \(error)")
                self.stream = nil
                completion(false)
                return
            }
            
            stream.startCapture { error in
                if let error = error {
                    print("[SCK Bridge] Failed to start capture: \(error)")
                    self.stream = nil
                    completion(false)
                } else {
                    print("[SCK Bridge] Audio capture stream started successfully!")
                    completion(true)
                }
            }
        }
    }
    
    func stop() {
        if let s = self.stream {
            s.stopCapture { _ in }
            self.stream = nil
        }
    }
    
    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of outputType: SCStreamOutputType) {
        // Discard video frames without processing
        guard outputType == .audio, sampleBuffer.isValid else { return }
        
        var bufferListSizeNeeded: Int = 0
        let checkStatus = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
            sampleBuffer,
            bufferListSizeNeededOut: &bufferListSizeNeeded,
            bufferListOut: nil,
            bufferListSize: 0,
            blockBufferAllocator: nil,
            blockBufferMemoryAllocator: nil,
            flags: 0,
            blockBufferOut: nil
        )
        guard bufferListSizeNeeded > 0 else { return }
        
        let rawBuffer = UnsafeMutableRawPointer.allocate(
            byteCount: bufferListSizeNeeded,
            alignment: MemoryLayout<AudioBufferList>.alignment
        )
        defer { rawBuffer.deallocate() }
        let ablPtr = rawBuffer.bindMemory(to: AudioBufferList.self, capacity: 1)
        
        var blockBuffer: CMBlockBuffer?
        let getStatus = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
            sampleBuffer,
            bufferListSizeNeededOut: nil,
            bufferListOut: ablPtr,
            bufferListSize: bufferListSizeNeeded,
            blockBufferAllocator: nil,
            blockBufferMemoryAllocator: nil,
            flags: 0,
            blockBufferOut: &blockBuffer
        )
        guard getStatus == noErr else { return }
        
        let abl = UnsafeMutableAudioBufferListPointer(ablPtr)
        let numBuffers = abl.count
        
        if numBuffers == 1, let mData = abl[0].mData {
            // Already interleaved stereo or mono
            let floatCount = Int32(abl[0].mDataByteSize / UInt32(MemoryLayout<Float>.size))
            let floatPtr = mData.assumingMemoryBound(to: Float.self)
            self.callback(floatPtr, floatCount)
        } else if numBuffers >= 2 {
            // Non-interleaved (separate L and R buffers) — standard for ScreenCaptureKit
            guard let leftData = abl[0].mData, let rightData = abl[1].mData else { return }
            let frames = Int(abl[0].mDataByteSize) / MemoryLayout<Float>.size
            let leftPtr = leftData.assumingMemoryBound(to: Float.self)
            let rightPtr = rightData.assumingMemoryBound(to: Float.self)
            
            let totalFloats = frames * 2
            if self.interleavedBuffer.count < totalFloats {
                self.interleavedBuffer = [Float](repeating: 0, count: totalFloats)
            }
            
            for i in 0..<frames {
                self.interleavedBuffer[i * 2] = leftPtr[i]
                self.interleavedBuffer[i * 2 + 1] = rightPtr[i]
            }
            
            self.interleavedBuffer.withUnsafeBufferPointer { ptr in
                if let base = ptr.baseAddress {
                    self.callback(base, Int32(totalFloats))
                }
            }
        }
    }
    
    func stream(_ stream: SCStream, didStopWithError error: Error) {
        print("[SCK Bridge] Stream stopped with error: \(error)")
    }
}

@_cdecl("sck_has_permission")
public func sck_has_permission() -> Bool {
    return CGPreflightScreenCaptureAccess()
}

@_cdecl("sck_request_permission")
public func sck_request_permission() -> Bool {
    return CGRequestScreenCaptureAccess()
}

@_cdecl("sck_start_audio_capture")
public func sck_start_audio_capture(callback: @escaping SCKAudioCallback) -> UnsafeMutableRawPointer? {
    if !CGPreflightScreenCaptureAccess() {
        print("[SCK Bridge] Requesting Screen & Audio recording access from macOS...")
        let _ = CGRequestScreenCaptureAccess()
    }

    let recorder = SCKRecorder(callback: callback)
    let sema = DispatchSemaphore(value: 0)
    var success = false
    
    recorder.start { ok in
        success = ok
        sema.signal()
    }
    
    let waitResult = sema.wait(timeout: .now() + 5.0)
    if waitResult == .success && success {
        let retained = Unmanaged.passRetained(recorder).toOpaque()
        return retained
    } else {
        recorder.stop()
        return nil
    }
}

@_cdecl("sck_stop_audio_capture")
public func sck_stop_audio_capture(handle: UnsafeMutableRawPointer) {
    let unmanaged = Unmanaged<SCKRecorder>.fromOpaque(handle)
    let recorder = unmanaged.takeRetainedValue()
    recorder.stop()
}

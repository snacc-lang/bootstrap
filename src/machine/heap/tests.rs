use super::Heap;

const BASE: usize = 1024;

fn one() -> (Heap, Vec<u8>) {
    (Heap::new(BASE, 1 << 16), vec![0; 1 << 16])
}

fn point(memory: &mut [u8], at: usize, to: usize) {
    memory[at..at + 8].copy_from_slice(&(to as u64).to_le_bytes());
}

#[test]
fn what_nothing_points_at_is_given_again() {
    let (mut heap, mut memory) = one();
    let lost = heap.allocate(&mut memory, 64).unwrap();
    let kept = heap.allocate(&mut memory, 64).unwrap();
    memory[lost] = 7;
    heap.collect(&memory, [kept]);
    assert_eq!(heap.allocate(&mut memory, 64), Some(lost));
    assert_eq!(memory[lost], 0);
}

#[test]
fn what_is_pointed_at_stays_also_from_inside_another_piece() {
    let (mut heap, mut memory) = one();
    let all: Vec<usize> = (0..4).map(|_| heap.allocate(&mut memory, 48).unwrap()).collect();
    // A root into the middle of the first, which points into the third.
    point(&mut memory, all[0] + 16, all[2] + 40);
    heap.collect(&memory, [all[0] + 33, all[3]]);
    assert_eq!(heap.allocate(&mut memory, 48), Some(all[1]));
    assert_eq!(heap.allocate(&mut memory, 48), Some(all[3] + 48));
}

#[test]
fn gaps_side_by_side_become_one_and_the_end_is_given_back() {
    let (mut heap, mut memory) = one();
    let all: Vec<usize> = (0..5).map(|_| heap.allocate(&mut memory, 32).unwrap()).collect();
    memory[all[4]] = 1;
    heap.collect(&memory, [all[2]]);
    assert_eq!(heap.allocate(&mut memory, 64), Some(all[0]));
    assert_eq!(heap.allocate(&mut memory, 96), Some(all[3]));
    assert_eq!(memory[all[4]], 0);
}

#[test]
fn nothing_comes_when_there_is_no_room() {
    let (mut heap, mut memory) = one();
    assert_eq!(heap.allocate(&mut memory, 1 << 16), None);
}
